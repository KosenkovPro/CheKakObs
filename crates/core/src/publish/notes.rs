//! Article-local footnotes. Only numeric identifiers enter the HTML.
//! Nested content goes through the normal publication filter before being moved.
use super::{BTreeMap, EDITION_LIMIT, Event, Result, html, references};
use std::borrow::Cow;

/// Inline explanations occupy a single source line. Append their definitions
/// after all original lines so that heading and block row numbers stay stable.
pub(super) fn expand(body: &str) -> Result<Cow<'_, str>> {
    if !body.contains("^[") && !body.contains("[^") {
        return Ok(Cow::Borrowed(body));
    }
    let notes = crate::footnotes::parse_from(body, &references::mask_code(body), 0);
    let mut edits = Vec::new();
    let mut definitions = String::new();
    let key = format!("ck-{}-", blake3::hash(body.as_bytes()).to_hex());
    let mut count = 0;
    for note in notes {
        let explanation = &body[note.body.clone()];
        if !note.inline {
            // Reading mode accepts two spaces on continuation lines. The
            // publication parser requires four, including inside lists.
            for line in explanation.lines().skip(1) {
                if line.starts_with("  ") && !line.starts_with("    ") && !line.trim().is_empty() {
                    let at = line.as_ptr() as usize - body.as_ptr() as usize;
                    edits.push((at..at, "  ".to_owned()));
                }
            }
            continue;
        }
        if explanation.trim().is_empty() {
            continue;
        }
        let marker = format!("[^{key}{count}]");
        definitions.push_str("\n\n");
        definitions.push_str(&marker);
        definitions.push_str(": ");
        definitions.push_str(explanation);
        edits.push((note.uses[0].1.clone(), marker));
        count += 1;
        if definitions.len() > EDITION_LIMIT {
            return Err("Слишком большой объём сносок".into());
        }
    }
    if edits.is_empty() {
        return Ok(Cow::Borrowed(body));
    }
    edits.sort_unstable_by_key(|(span, _)| span.start);
    let mut output = String::new();
    let mut cursor = 0;
    for (span, value) in edits {
        output.push_str(&body[cursor..span.start]);
        output.push_str(&value);
        cursor = span.end;
        if output.len() + definitions.len() + body.len() - cursor > EDITION_LIMIT {
            return Err("Слишком большой объём сносок".into());
        }
    }
    output.push_str(&body[cursor..]);
    output.push_str(&definitions);
    if count > 0 {
        // A trailing unclosed fence or HTML block can swallow appended
        // definitions. Keep the original Markdown instead of exposing IDs.
        let mut refs = 0;
        let mut defs = 0;
        for event in super::parser(&output) {
            match event {
                Event::FootnoteReference(label) if label.starts_with(&key) => refs += 1,
                Event::Start(super::Tag::FootnoteDefinition(label)) if label.starts_with(&key) => {
                    defs += 1
                }
                _ => {}
            }
        }
        if refs != count || defs != count {
            return Ok(Cow::Borrowed(body));
        }
    }
    Ok(Cow::Owned(output))
}

// Use the same Unicode label equivalence as the Markdown parser.
fn label_key(label: &str) -> String {
    unicase::UniCase::new(label).to_folded_case()
}

/// A fragment may refer to definitions at the end of the source article.
/// Resolve references in the original context (including code fences), but
/// copy only the definition lines recognized by the reading projection.
/// In particular, lazy continuation must not include the following paragraph.
pub(super) fn include_referenced(
    source: &str,
    rows: std::ops::Range<usize>,
    fragment: &mut String,
) -> Result<()> {
    use std::collections::BTreeSet;
    if !fragment.contains("[^") {
        return Ok(());
    }
    let mut defs = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();
    let mut owners = BTreeMap::new();
    for note in crate::footnotes::parse_from(source, &references::mask_code(source), 0) {
        let Some(label) = note.label else { continue };
        let key = label_key(&source[label.clone()]);
        let span = label.start - 2..note.body.end;
        owners.insert(span.start, (span.end, key.clone()));
        let duplicate = defs
            .insert(
                key.clone(),
                (note.row as usize, note.end_row as usize, span),
            )
            .is_some();
        if duplicate || note.duplicate_definition {
            ambiguous.insert(key);
        }
    }
    if defs.is_empty() {
        return Ok(());
    }
    let mut pending = Vec::new();
    let mut dependencies: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut cursor = super::LineCursor::default();
    let mut available = BTreeSet::new();
    for (event, span) in super::parser(source).into_offset_iter() {
        match event {
            Event::Start(super::Tag::FootnoteDefinition(label)) => {
                let key = label_key(&label);
                if !available.insert(key.clone()) {
                    ambiguous.insert(key);
                }
            }
            Event::FootnoteReference(label) => {
                let key = label_key(&label);
                if rows.contains(&cursor.at(source, span.start)) {
                    pending.push(key);
                } else if let Some((_, (end, owner))) = owners.range(..=span.start).next_back()
                    && span.end <= *end
                {
                    dependencies.entry(owner.clone()).or_default().push(key);
                }
            }
            _ => {}
        }
    }
    let original = fragment.len();
    let mut copied = BTreeSet::new();
    while let Some(key) = pending.pop() {
        let Some((first, last, span)) = defs.get(&key) else {
            continue;
        };
        if (*first < rows.end && *last >= rows.start)
            || ambiguous.contains(&key)
            || !available.contains(&key)
            || !copied.insert(key.clone())
        {
            continue;
        }
        if fragment.len() + span.len() + 2 > EDITION_LIMIT {
            return Err("Слишком большой объём сносок".into());
        }
        fragment.push_str("\n\n");
        fragment.push_str(&source[span.clone()]);
        if let Some(children) = dependencies.remove(&key) {
            pending.extend(children);
        }
    }
    if copied.is_empty() {
        return Ok(());
    }
    // An open fence or HTML block in a truncated fragment can absorb the
    // appended source. Require each addition to remain a definition.
    for (event, span) in super::parser(fragment).into_offset_iter() {
        if span.start >= original
            && let Event::Start(super::Tag::FootnoteDefinition(label)) = event
        {
            copied.remove(&label_key(&label));
        }
    }
    if !copied.is_empty() {
        fragment.truncate(original);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Notes<'a> {
    uses: BTreeMap<String, (usize, usize)>,
    open: Vec<(String, usize, usize)>,
    bodies: Vec<(String, Vec<Event<'a>>, String)>,
}

impl<'a> Notes<'a> {
    pub fn reference(&mut self, label: &str, page: usize) -> (String, String) {
        let next = self.uses.len() + 1;
        let (number, count) = self.uses.entry(label_key(label)).or_insert((next, 0));
        *count += 1;
        let text = format!("[{number}]");
        let link = format!(
            r##"<sup id="p{page}-ref{number}-{count}"><a role="doc-noteref" href="#p{page}-fn{number}">{text}</a></sup>"##
        );
        (text, link)
    }

    pub fn begin(&mut self, label: &str, events: usize, preview: usize) {
        self.open.push((label_key(label), events, preview));
    }

    pub fn finish(&mut self, events: &mut Vec<Event<'a>>, preview: &mut String) -> Result<()> {
        let (label, start, offset) = self.open.pop().ok_or("Некорректная сноска")?;
        self.bodies
            .push((label, events.split_off(start), preview.split_off(offset)));
        Ok(())
    }

    pub fn append(mut self, page: usize, output: &mut String, preview: &mut String) -> Result<()> {
        if self.bodies.is_empty() {
            return Ok(());
        }
        self.bodies
            .sort_by_key(|(label, ..)| self.uses.get(label).map_or(usize::MAX, |v| v.0));
        let mut next = self.uses.len() + 1;
        output.push_str(r#"<section class="footnotes" role="doc-endnotes"><ol>"#);
        for (label, events, text) in self.bodies {
            let (number, count) = self.uses.remove(&label).unwrap_or_else(|| {
                let n = next;
                next += 1;
                (n, 0)
            });
            output.push_str(&format!(r#"<li id="p{page}-fn{number}" value="{number}">"#));
            html::push_html(output, events.into_iter());
            preview.push_str(&format!("\n[{number}] {}\n", text.trim()));
            for which in 1..=count {
                output.push_str(&format!(
                    r##" <a role="doc-backlink" href="#p{page}-ref{number}-{which}">↩{which}</a>"##
                ));
            }
            output.push_str("</li>");
            if output.len() > EDITION_LIMIT {
                return Err("Размер сайта превышает 32 МиБ".into());
            }
        }
        output.push_str("</ol></section>");
        Ok(())
    }
}
