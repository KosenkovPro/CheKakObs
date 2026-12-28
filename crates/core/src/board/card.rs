use crate::{Format, Inline, ReadingLine, graph, markup::Markup, reading, references};

use std::{
    ops::{Deref, Range},
    sync::Arc,
};

pub struct CardPreview {
    pub line: ReadingLine,
    pub truncated: bool,
    pub blocks: Vec<CardBlock>,
    pub tasks: super::CardTasks,
    pub note_tasks: Vec<(usize, crate::Task)>,
    pub fold_source: Option<[u8; 32]>,
}
impl CardPreview {
    /// Keep original block indices so nested folds and actions remain stable.
    pub fn visible_blocks(&self) -> impl Iterator<Item = (usize, &CardBlock)> {
        let mut hidden = None;
        self.blocks.iter().enumerate().filter(move |(i, block)| {
            if let Some(root) = hidden
                && block.parent.is_some_and(|p| p >= root)
            {
                return false;
            }
            hidden =
                matches!(&block.style,CardStyle::Callout(c) if c.fold==Some(true)).then_some(*i);
            true
        })
    }

    fn visible_objects<'a, T: 'a>(
        &'a self,
        select: impl Fn(&'a Inline) -> Option<&'a T> + 'a,
    ) -> impl Iterator<Item = (&'a Range<usize>, &'a T)> {
        let mut blocks = self.visible_blocks().peekable();
        self.spans.iter().filter_map(move |(range, action)| {
            let value = select(action)?;
            while blocks.next_if(|(_, b)| b.text.end <= range.start).is_some() {}
            blocks
                .peek()
                .is_some_and(|(_, b)| b.text.contains(&range.start))
                .then_some((range, value))
        })
    }

    pub fn visible_figures(&self) -> impl Iterator<Item = (&Range<usize>, &crate::Figure)> {
        self.visible_objects(|action| match action {
            Inline::Formula(f) => Some(f),
            _ => None,
        })
    }

    pub fn visible_pictures(&self) -> impl Iterator<Item = &crate::Picture> {
        self.visible_objects(|action| match action {
            Inline::Picture(pic) => Some(pic),
            _ => None,
        })
        .map(|(_, pic)| pic)
    }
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
            truncated: false,
            blocks: vec![],
            note_tasks: Vec::new(),
            tasks: Default::default(),
            fold_source: None,
        }
    }
}
pub struct CardBlock {
    pub text: Range<usize>,
    pub style: CardStyle,
    pub parent: Option<usize>,
    /// Bytes reserved for text-only markers in the searchable preview.
    pub marker: usize,
}
pub struct CardCode {
    pub info: crate::LiveCode,
    pub folded: bool,
    pub at_end: bool,
}
impl CardCode {
    pub fn foldable(&self) -> bool {
        !self.info.diagram && self.info.contents.trim_end_matches('\n').contains('\n')
    }
}
impl CardBlock {
    pub fn displayed<'a>(&self, text: &'a str) -> &'a str {
        let body = &text[self.text.clone()];
        if matches!(&self.style,CardStyle::Code(c) if c.folded) {
            body.lines().next().unwrap_or("")
        } else {
            body
        }
    }
    pub fn set_fold(&mut self, closed: bool) -> bool {
        match &mut self.style {
            CardStyle::Code(c) if c.foldable() => c.folded = closed,
            CardStyle::Callout(c) if c.fold.is_some() => c.fold = Some(closed),
            _ => return false,
        }
        true
    }
}
pub enum CardStyle {
    Paragraph,
    Illustrated,
    Callout(crate::Callout),
    Task {
        line: usize,
        done: bool,
    },
    Heading(usize),
    Code(Box<CardCode>),
    Table {
        header: bool,
        alternate: bool,
        align: Arc<[crate::ColumnAlignment]>,
        cells: Vec<Range<usize>>,
    },
}

fn push_block(
    blocks: &mut Vec<CardBlock>,
    text: Range<usize>,
    style: CardStyle,
    parent: Option<usize>,
    marker: usize,
) {
    if parent.is_none()
        && matches!(style, CardStyle::Paragraph)
        && let Some(CardBlock {
            text: previous,
            style: CardStyle::Paragraph,
            parent: None,
            ..
        }) = blocks.last_mut()
    {
        previous.end = text.end;
    } else {
        blocks.push(CardBlock {
            text,
            style,
            parent,
            marker,
        });
    }
}

// Keep ranges in the displayed UTF-8 string. A card is a read-only excerpt:
// no task revision, transclusion, query execution or file access here.
#[cfg(test)]
fn render(from: &str, raw: &str) -> CardPreview {
    render_with(None, from, raw)
}

pub(super) fn render_with(vault: Option<&crate::Vault>, from: &str, raw: &str) -> CardPreview {
    if !raw.contains([
        '$', ':', '%', '*', '_', '~', '[', '=', '`', '#', '>', '-', '+', '\n', '\r',
    ]) {
        return ReadingLine {
            text: raw.to_owned(),
            ..Default::default()
        }
        .into();
    }
    let original = raw;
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
    let mut figures = crate::figures(raw).into_iter().peekable();
    let total_rows = raw.lines().count();
    let mut code = blocks.into_iter().peekable();
    let mut picture_budget = 128usize;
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
        while figures.next_if(|f| f.first < row).is_some() {}
        while code.next_if(|b| b.start < row).is_some() {}
        let in_code = code.peek().is_some_and(|b| b.start == row);
        let quote = quotes.parse(line, layout.len(), in_code);
        if let Some(f) = figures.next_if(|f| {
            f.first == row && f.last > row && f.figure.kind == crate::FigureKind::Display
        }) {
            skip = f.last + 1;
            result.text.push_str(&raw[f.range]);
            let range = base..result.text.len();
            result
                .spans
                .push((range.clone(), Inline::Formula(f.figure)));
            push_block(&mut layout, range, CardStyle::Illustrated, quote.parent, 0);
            continue;
        }
        if in_code {
            let block = code.next().unwrap();
            skip = block.end;
            result.text.push_str(block.text.trim_end_matches('\n'));
            if base < result.text.len() {
                let range = base..result.text.len();
                let diagram = figures.next_if(|f| {
                    f.first == row
                        && f.figure.kind == crate::FigureKind::Mermaid
                        && f.last + 1 == block.end
                });
                let info = crate::LiveCode::from_block(&block, 0, diagram.is_some(), false);
                if let Some(f) = diagram {
                    result
                        .spans
                        .push((range.clone(), Inline::Formula(f.figure)));
                }
                result.formats.push((range, Format::Code));
                push_block(
                    &mut layout,
                    base..result.text.len(),
                    CardStyle::Code(Box::new(CardCode {
                        info,
                        folded: false,
                        at_end: block.end >= total_rows,
                    })),
                    quote.parent,
                    0,
                );
            }
            continue;
        }
        let mut rest = line.trim_start();
        let mut prefix = String::new();
        while let Some(tail) = rest.strip_prefix('>') {
            prefix.push_str("│ ");
            rest = tail.trim_start();
        }
        let mut marker = 0;
        let mut task = None;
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
            marker = prefix.len() - quote.fallback.len();
            &line[quote.prefix..]
        } else if let Some(&(col, done)) = tasks.get(&row) {
            prefix.push_str(if done { "☑ " } else { "☐ " });
            marker = prefix.len();
            task = Some(done);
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
        while let Some(f) = figures.next_if(|f| f.first == row) {
            if f.last == row
                && f.range.start >= offset
                && f.range.end <= end
                && table.as_ref().is_none_or(|t| t.contains_span(&f.range))
            {
                tokens.push((
                    f.range.start - offset..f.range.end - offset,
                    raw[f.range].to_owned(),
                    Inline::Formula(f.figure),
                ));
            }
        }
        while let Some((r, _, target)) = links.next_if(|(r, ..)| r.start < end) {
            if r.start < offset || r.end > end || target.is_empty() {
                continue;
            }
            if raw[..r.start].ends_with('!') {
                let span = r.start - 1..r.end;
                if let Some(v) = vault
                    && picture_budget > 0
                    && span.start >= offset
                    && !crate::delimiters::escaped(raw, span.start)
                    && visible.get(span.clone()) == Some(&raw[span.clone()])
                    && let Some(Ok(pic)) = v.picture_at(
                        from,
                        defined
                            .embed(span.start, &raw[span.clone()])
                            .as_deref()
                            .unwrap_or(&raw[span.clone()]),
                        &span,
                        table.as_ref(),
                    )
                {
                    picture_budget -= 1;
                    let label = pic.path.rsplit('/').next().unwrap_or(&pic.path).to_owned();
                    tokens.push((
                        span.start - offset..span.end - offset,
                        label,
                        Inline::Picture(pic),
                    ));
                }
                continue;
            }
            if (target.contains(':') || target.starts_with("//"))
                && crate::web::address(target).is_err()
            {
                continue;
            }
            if let Some(v) = vault
                && picture_budget > 0
                && raw[r.clone()].contains("![")
            {
                for (span, pic) in v
                    .caption_pictures(
                        from,
                        &raw[r.clone()],
                        target,
                        |at, image| defined.embed(at, image),
                        &r,
                        table.as_ref(),
                    )
                    .into_iter()
                    .take(picture_budget)
                {
                    if visible.get(span.clone()) == Some(&raw[span.clone()]) {
                        picture_budget -= 1;
                        tokens.push((
                            span.start - offset..span.end - offset,
                            pic.path.rsplit('/').next().unwrap_or(&pic.path).to_owned(),
                            Inline::Picture(pic),
                        ));
                    }
                }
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
                    alternate: (t.original.row - t.original.header) % 2 == 1,
                    align: t.original.align,
                    cells: t.cells.into_iter().map(shift).collect(),
                };
                push_block(&mut layout, base..result.text.len(), style, quote.parent, 0);
            }
            continue;
        }
        if quote.parent.is_some() && quote.header.is_none() && task.is_none() {
            marker = prefix.strip_prefix("│ ").map_or(0, |_| "│ ".len());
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
            if let Some(header) = &quote.header {
                CardStyle::Callout(header.clone())
            } else if let Some(done) = task {
                CardStyle::Task {
                    line: row + 1,
                    done,
                }
            } else {
                heading.map_or_else(
                    || {
                        if out
                            .spans
                            .iter()
                            .any(|(_, a)| matches!(a, Inline::Picture(_) | Inline::Formula(_)))
                        {
                            CardStyle::Illustrated
                        } else {
                            CardStyle::Paragraph
                        }
                    },
                    CardStyle::Heading,
                )
            },
            quote.parent,
            marker,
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
    let fold_source = layout
        .iter()
        .any(|b| {
            matches!(&b.style, CardStyle::Callout(c) if c.fold.is_some())
                || matches!(&b.style,CardStyle::Code(c) if c.foldable())
        })
        .then(|| {
            let mut hash = blake3::Hasher::new();
            hash.update(from.as_bytes())
                .update(&[0])
                .update(original.as_bytes());
            *hash.finalize().as_bytes()
        });
    CardPreview {
        note_tasks: Vec::new(),
        tasks: Default::default(),
        fold_source,
        line: result,
        truncated: false,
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
