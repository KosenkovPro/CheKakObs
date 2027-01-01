use super::*;

pub(super) struct Renderer<'a> {
    plan: &'a Plan,
    v: &'a Vault,
    ids: &'a BTreeMap<&'a String, usize>,
    strict: bool,
    pub(super) revisions: BTreeMap<String, String>,
    pub(super) tag_index: TagIndex,
    pub(super) hidden: usize,
    stack: Vec<(usize, Option<usize>)>,
    pub(super) note_embeds: usize,
    pub(super) linked_embeds: usize,
    attempts: usize,
    remaining: usize,
}

impl<'a> Renderer<'a> {
    pub(super) fn new(
        plan: &'a Plan,
        v: &'a Vault,
        ids: &'a BTreeMap<&'a String, usize>,
        strict: bool,
    ) -> Self {
        Self {
            plan,
            v,
            ids,
            strict,
            revisions: BTreeMap::new(),
            tag_index: TagIndex::default(),
            hidden: 0,
            stack: Vec::new(),
            note_embeds: 0,
            linked_embeds: 0,
            attempts: 0,
            remaining: 2 * LIMIT,
        }
    }

    // Only called after resolving a unique destination in this edition.
    // Key cycles by resolved location so spelling and aliases cannot bypass them.
    fn embed(&mut self, q: &str, id: usize, url: &str) -> Result<Option<(String, String)>> {
        self.linked_embeds += 1;
        if self.stack.len() >= 6 || self.attempts >= 1024 || self.remaining == 0 {
            return Ok(None);
        }
        let page = &self.plan.pages[q];
        let row = if let Some((_, part)) = url.split_once('#') {
            let Some(row) = page.fragment(url) else {
                return Ok(None);
            };
            let Ok(key) = percent_encoding::percent_decode_str(part).decode_utf8() else {
                return Ok(None);
            };
            if !key.starts_with('^')
                && references::unique_navigation_row(&page.headings, part) != Some(row)
            {
                return Ok(None);
            }
            Some(row)
        } else {
            None
        };
        if self.stack.contains(&(id, row)) {
            return Ok(None);
        }
        self.attempts += 1;
        let instance = self.ids.len() + self.attempts;
        let note = self.v.read(q)?;
        if note.rev != page.rev {
            return Err(CHANGED.into());
        }
        let Some(left) = self.remaining.checked_sub(note.text.len()) else {
            self.remaining = 0;
            return Ok(None);
        };
        self.remaining = left;
        let (_, body) = page_content(&note.text, self.plan.standalone)?;
        let fragment = if row.is_some() {
            let references::FragmentResolution::Found { rows, marker } =
                references::resolve_fragment(&body, url)
            else {
                return Ok(None);
            };
            let mut selected = String::new();
            for (index, line) in body.lines().enumerate().take(rows.end).skip(rows.start) {
                let line = if Some(index) == marker
                    && let Some(suffix) = references::block_id(line)
                {
                    line.trim_end()
                        .strip_suffix(suffix)
                        .unwrap_or(line)
                        .trim_end()
                } else {
                    line
                };
                selected.push_str(line);
                selected.push('\n');
            }
            notes::include_referenced(&body, rows, &mut selected)?;
            Some(selected)
        } else {
            None
        };
        self.linked_embeds -= 1;
        self.note_embeds += 1;
        self.stack.push((id, row));
        let result = self.render(q, id, instance, &body, fragment.as_deref());
        self.stack.pop();
        result.map(Some)
    }

    pub(super) fn render(
        &mut self,
        p: &str,
        id: usize,
        instance: usize,
        source: &str,
        fragment: Option<&str>,
    ) -> Result<(String, String)> {
        let nested = id != instance;
        if !nested {
            self.stack.push((id, None));
        }
        let (plan, ids, v, strict) = (self.plan, self.ids, self.v, self.strict);
        let mut html = String::new();
        let mut preview = String::new();
        let body = notes::expand(fragment.unwrap_or(source))?;
        let mut footnotes = notes::Notes::default();
        let mut tags = Vec::new();
        if !nested && !plan.standalone && !plan.site.hide_tags {
            crate::tags::inline_tags(&body, &references::mask_code(&body), 0, &mut tags);
        }
        let mut tags = tags.into_iter().peekable();
        let mut in_code = false;
        // Preserve reference-style links and images whose definitions live
        // outside the excerpt. Never splice raw destinations into Markdown.
        let original = fragment
            .filter(|_| source.contains("]:"))
            .map(|_| parser(source).into_offset_iter());
        let resolve = |broken: pulldown_cmark::BrokenLink<'_>| {
            let def = original
                .as_ref()?
                .reference_definitions()
                .get(&broken.reference)?;
            Some((def.dest.clone(), "".into()))
        };
        let mut input =
            Parser::new_with_broken_link_callback(&body, parser_options(), Some(resolve))
                .into_offset_iter()
                .peekable();
        let mut cursor = LineCursor::default();
        let mut anchors = if nested {
            BTreeSet::new()
        } else {
            plan.pages[p]
                .blocks
                .values()
                .copied()
                .chain(plan.pages[p].headings.iter().map(|h| h.row))
                .collect::<BTreeSet<_>>()
        };
        let mut events = vec![];
        let mut outline = ArticleOutline::default();
        let mut size = html.len();
        while let Some((mut e, span)) = input.next() {
            match &e {
                Event::Start(Tag::CodeBlock(_)) => in_code = true,
                Event::End(pulldown_cmark::TagEnd::CodeBlock) => in_code = false,
                Event::Text(text) if !in_code && body.get(span.clone()) == Some(text.as_ref()) => {
                    while let Some(tag) = tags.next_if(|t| t.span.start < span.end) {
                        if tag.span.start >= span.start && tag.span.end <= span.end {
                            self.tag_index.add(&tag.name, id)?;
                        }
                    }
                }
                _ => {}
            }
            if !anchors.is_empty()
                && matches!(
                    e,
                    Event::Start(
                        Tag::Heading { .. }
                            | Tag::Paragraph
                            | Tag::CodeBlock(_)
                            | Tag::BlockQuote(_)
                            | Tag::Table(_)
                    ) | Event::Text(_)
                )
            {
                let row = cursor.at(&body, span.start);
                // A quote can start on the same row as its first heading.
                // Let the heading own the anchor and the article outline entry.
                let on_heading = matches!(e, Event::Start(Tag::BlockQuote(_)))
                    && plan.pages[p]
                        .headings
                        .binary_search_by_key(&row, |h| h.row)
                        .is_ok();
                if !on_heading && anchors.remove(&row) {
                    if let Event::Start(Tag::Heading {
                        level, id: anchor, ..
                    }) = &mut e
                    {
                        *anchor = Some(format!("p{id}-r{row}").into());
                        if !plan.standalone && !plan.site.hide_outline {
                            outline.current = Some((row, *level as usize, String::new()));
                        }
                    } else {
                        events.push(Event::Html(
                            format!("<span id=\"p{id}-r{row}\"></span>").into(),
                        ));
                    }
                }
            }
            let embedded = matches!(&e, Event::Start(Tag::Image { .. }));
            match e {
                Event::Start(Tag::FootnoteDefinition(label)) => {
                    footnotes.begin(&label, events.len(), preview.len());
                }
                Event::End(pulldown_cmark::TagEnd::FootnoteDefinition) => {
                    footnotes.finish(&mut events, &mut preview)?;
                }
                Event::FootnoteReference(label) => {
                    let (text, link) = footnotes.reference(&label, instance);
                    size += link.len();
                    if size > LIMIT {
                        return Err("Размер сайта превышает 32 МиБ".into());
                    }
                    outline.text(&text);
                    preview.push_str(&text);
                    events.push(Event::Html(link.into()));
                }
                Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                    let mut depth = 1;
                    let mut label = String::new();
                    for (inner, _) in input.by_ref() {
                        match inner {
                            Event::Start(_) => depth += 1,
                            Event::End(_) => depth -= 1,
                            Event::Text(t) | Event::Code(t) => label.push_str(&t),
                            Event::SoftBreak if strict => label.push(' '),
                            Event::SoftBreak | Event::HardBreak => label.push('\n'),
                            _ => {}
                        }
                        if depth == 0 {
                            break;
                        }
                    }
                    let dest = target(v, p, &dest_url);
                    let snippet = if let Some(ref q) = dest
                        && let Some(i) = ids.get(q)
                    {
                        if label.is_empty() || label == dest_url.as_ref() {
                            label = title(q).into()
                        }
                        outline.text(&label);
                        preview.push_str(&label);
                        let suffix = plan.pages[q]
                            .fragment(&dest_url)
                            .map(|r| format!("-r{r}"))
                            .unwrap_or_default();
                        let link = format!(
                            "<a href=\"#p{i}{suffix}\">{}</a>",
                            esc(&label).replace('\n', "<br>")
                        );
                        if embedded && let Some((content, text)) = self.embed(q, *i, &dest_url)? {
                            preview.push('\n');
                            preview.push_str(&text);
                            preview.push('\n');
                            if matches!(events.last(), Some(Event::Start(Tag::Paragraph)))
                                && matches!(
                                    input.peek(),
                                    Some((Event::End(pulldown_cmark::TagEnd::Paragraph), _))
                                )
                            {
                                events.pop();
                                input.next();
                                format!("<section class=\"note-embed\">{link}{content}</section>")
                            } else {
                                // Inline contexts (including table cells) cannot contain
                                // article markup. Nested previews omit attachment paths.
                                format!(
                                    "<span class=\"note-embed\">{link} {}</span>",
                                    esc(text.trim())
                                )
                            }
                        } else {
                            link
                        }
                    } else if let Some(ref q) = dest
                        && plan.rule(q) != Some(false)
                        && !plan.omitted.contains(q)
                        && let Some(rev) = plan.media.get(q)
                    {
                        let data = v.image_bytes(q)?;
                        if &v.revision(q, &data) != rev {
                            return Err(CHANGED.into());
                        }
                        self.revisions.insert(q.clone(), rev.clone());
                        outline.text("[Изображение]");
                        if nested {
                            preview.push_str("[Изображение]");
                        } else {
                            preview.push_str(&format!("[Изображение · {q}]"));
                        }
                        let attributes = if embedded {
                            image_attributes(&label, &dest_url)
                        } else {
                            "alt=\"\" ".into()
                        };
                        format!(
                            "<img {attributes}src=\"data:image/{};base64,{}\">",
                            mime(q).ok_or(CHANGED)?,
                            BASE64_STANDARD.encode(data)
                        )
                    } else {
                        self.hidden += 1;
                        if plan.standalone && !label.is_empty() {
                            preview.push_str(&label);
                            esc(&label).replace('\n', "<br>")
                        } else {
                            outline.text("[Ссылка скрыта]");
                            preview.push_str("[Ссылка скрыта]");
                            "<i>[Ссылка скрыта]</i>".into()
                        }
                    };
                    size += snippet.len();
                    if size > LIMIT {
                        return Err("Размер сайта превышает 32 МиБ".into());
                    }
                    events.push(Event::Html(snippet.into()));
                }
                Event::Html(_) | Event::InlineHtml(_) => {
                    self.hidden += 1;
                }
                Event::SoftBreak | Event::HardBreak => {
                    outline.text(" ");
                    if strict && matches!(e, Event::SoftBreak) {
                        preview.push(' ');
                        events.push(Event::Text(" ".into()));
                    } else {
                        preview.push('\n');
                        events.push(Event::HardBreak);
                    }
                }
                other => {
                    match &other {
                        Event::Text(s) | Event::Code(s) => {
                            outline.text(s);
                            preview.push_str(s);
                        }
                        Event::End(pulldown_cmark::TagEnd::Heading(_)) => {
                            outline.finish(id);
                            preview.push('\n');
                        }
                        Event::End(
                            pulldown_cmark::TagEnd::Paragraph | pulldown_cmark::TagEnd::Item,
                        ) => preview.push('\n'),
                        _ => {}
                    }
                    events.push(other)
                }
            }
        }
        outline.append(&mut html);
        html::push_html(&mut html, events.into_iter());
        footnotes.append(instance, &mut html, &mut preview)?;
        if !nested {
            self.stack.pop();
        }
        Ok((html, preview))
    }
}
