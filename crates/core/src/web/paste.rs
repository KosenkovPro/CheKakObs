//! Clipboard fragments are data. Never load resources, execute markup or copy raw HTML.
use super::{Result, address, escape_fragment, fenced, markdown_destination};
use html5ever::tokenizer::{
    BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, states::RawKind,
};

mod grid;

const LIMIT: usize = 1_048_576;
const BAD: &str =
    "Не удалось безопасно преобразовать HTML. Используйте вставку без форматирования.";

#[derive(Default)]
struct Frame {
    name: String,
    text: String,
    link: Option<String>,
    number: usize,
    hidden: bool,
    task: Option<bool>,
    literal: bool,
    rows: Vec<grid::Row>,
    row: grid::Row,
    cell: grid::Cell,
}

#[derive(Default)]
struct Fragment {
    stack: Vec<Frame>,
    failed: bool,
    formatted: bool,
    candidate: Option<grid::Rendered>,
}

fn block(out: &mut String, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    if !out.is_empty() && !out.ends_with("\n\n") {
        out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
    }
    out.push_str(text);
    out.push_str("\n\n");
}

fn inline(out: &mut String, value: &str, left: &str, right: &str) {
    if value.starts_with(char::is_whitespace) && !out.ends_with(char::is_whitespace) {
        out.push(' ');
    }
    if !value.trim().is_empty() {
        out.push_str(left);
        out.push_str(value.trim());
        out.push_str(right);
    }
    if value.ends_with(char::is_whitespace) && !out.ends_with(char::is_whitespace) {
        out.push(' ');
    }
}

pub struct HtmlPaste {
    pub markdown: String,
    pub formatted: bool,
    /// Available only when the entire fragment is one table.
    pub table_tsv: Option<String>,
}

impl HtmlPaste {
    /// Insert a standalone table as a block. Without separating lines the
    /// adjacent paragraph can become part of the header or last data row.
    pub fn note_edit(
        &self,
        src: &str,
        selections: &[(std::ops::Range<usize>, bool)],
    ) -> Result<crate::FormatEdit> {
        if self.table_tsv.is_none() {
            return crate::paste_note_text(src, selections, &self.markdown, false);
        }
        if (self.markdown.len() + 4).saturating_mul(selections.len()) > 16 * 1024 * 1024 {
            return Err("Суммарный размер вставки превышает 16 МиБ".into());
        }
        let mut edits = Vec::with_capacity(selections.len());
        for (i, (r, _)) in selections.iter().enumerate() {
            src.get(r.clone()).ok_or("Недопустимое выделение")?;
            let before = &src[..r.start];
            let after = &src[r.end..];
            let mut value = String::new();
            if !before.is_empty() && !before.ends_with("\n\n") {
                value.push_str(if before.ends_with('\n') { "\n" } else { "\n\n" });
            }
            value.push_str(&self.markdown);
            let caret = value.len();
            if !after.is_empty() && !after.starts_with("\n\n") {
                value.push_str(if after.starts_with('\n') {
                    "\n"
                } else {
                    "\n\n"
                });
            }
            edits.push((r.clone(), value, caret..caret, i));
        }
        let edit = crate::formatting::combine(src, selections, edits)?;
        if !edit.body_only(src) {
            return Err("Таблица не может менять свойства заметки".into());
        }
        Ok(edit)
    }
}

impl Fragment {
    fn close(&mut self) -> Result<()> {
        let f = self.stack.pop().ok_or(BAD)?;
        let p = self.stack.last_mut().ok_or(BAD)?;
        if f.hidden {
            return Ok(());
        }
        let text = f.text.as_str();
        let body = text.trim();
        let out = &mut p.text;
        if p.literal {
            out.push_str(text);
            return Ok(());
        }
        let name = f.name.as_str();
        match name {
            "strong" | "b" => inline(out, text, "**", "**"),
            "i" | "em" => inline(out, text, "*", "*"),
            "del" | "strike" | "s" => inline(out, text, "~~", "~~"),
            "mark" => inline(out, text, "==", "=="),
            "a" if f.link.is_some() => {
                let url = markdown_destination(&f.link.unwrap());
                inline(out, text, "[", &format!("](<{url}>)"));
            }
            "code" | "kbd" if !body.is_empty() => {
                let width = 1 + text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
                if width > 128 {
                    return Err(BAD.into());
                }
                let fence = "`".repeat(width);
                let pad = if body.starts_with('`') || body.ends_with('`') {
                    " "
                } else {
                    ""
                };
                inline(
                    out,
                    text,
                    &format!("{fence}{pad}"),
                    &format!("{pad}{fence}"),
                );
            }
            "pre" => block(out, &fenced(text.trim_end_matches('\n'), "")?),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = (name.as_bytes()[1] - b'0') as usize;
                block(out, &format!("{} {body}", "#".repeat(level)));
            }
            "blockquote" => block(
                out,
                &body
                    .lines()
                    .map(|line| format!("> {line}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            "li" => {
                let prefix = if p.name == "ol" {
                    let n = p.number;
                    p.number += 1;
                    format!("{n}. ")
                } else {
                    "- ".into()
                };
                out.push_str(&prefix);
                if let Some(checked) = f.task {
                    out.push_str(if checked { "[x] " } else { "[ ] " });
                }
                out.push_str(&body.replace('\n', &format!("\n{}", " ".repeat(prefix.len()))));
                out.push('\n');
            }
            "ul" | "ol" if p.name == "li" => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(body);
            }
            "ul" | "ol" => block(out, body),
            "td" | "th" if p.name == "tr" => {
                let mut cell = f.cell;
                cell.text = crate::table_edit::escape_pipes(
                    &body.replace('\n', "<br>").replace('\t', "&#9;"),
                );
                p.row.cells.push(cell);
            }
            "tr" if body.is_empty() => p.rows.push(f.row),
            "tr" | "td" | "th" => return Err(BAD.into()),
            "thead" | "tbody" | "tfoot" => {
                if let Some(last) = p.rows.last_mut() {
                    last.group_end = true;
                }
                let mut rows = f.rows;
                if let Some(last) = rows.last_mut() {
                    last.group_end = true;
                }
                p.rows.extend(rows);
            }
            "table" => {
                let rendered = grid::render(&f.rows)?;
                if !body.is_empty() {
                    block(out, body);
                }
                block(out, rendered.markdown.trim_end());
                self.candidate = Some(rendered);
            }
            "p" | "div" | "article" | "section" | "main" => {
                block(out, body);
                return Ok(());
            }
            _ => {
                out.push_str(text);
                return Ok(());
            }
        }
        self.formatted = true;
        Ok(())
    }

    // HTML allows omitting end tags on adjacent cells, rows and row groups.
    // Close only within the nearest table, including open inline formatting.
    fn start_table_part(&mut self, name: &str) {
        let ends = match name {
            "td" | "th" => &["td", "th"][..],
            "tr" => &["tr"][..],
            "tbody" | "thead" | "tfoot" => &["tr", "tbody", "thead", "tfoot"][..],
            "table" => {
                if self.stack.iter().any(|f| f.name == "table") {
                    self.failed = true;
                }
                return;
            }
            _ => return,
        };
        let start = self
            .stack
            .iter()
            .rposition(|f| f.name == "table")
            .map_or(1, |i| i + 1);
        if let Some(i) = self.stack[start..]
            .iter()
            .position(|f| ends.contains(&f.name.as_str()))
        {
            while self.stack.len() > start + i {
                if self.close().is_err() {
                    self.failed = true;
                    return;
                }
            }
        }
        // Clipboard fragments can start with a run of cells, without a row.
        if matches!(name, "td" | "th")
            && self.stack.last().is_some_and(|p| {
                matches!(p.name.as_str(), "" | "table" | "thead" | "tbody" | "tfoot")
            })
        {
            self.stack.push(Frame {
                name: "tr".into(),
                hidden: self.stack.last().unwrap().hidden,
                ..Default::default()
            });
        }
    }

    fn finish(&mut self, name: &str) {
        if let Some(i) = self.stack.iter().rposition(|f| f.name == name) {
            while self.stack.len() > i && i > 0 {
                if self.close().is_err() {
                    self.failed = true;
                    break;
                }
            }
        }
    }
}

impl TokenSink for Fragment {
    type Handle = ();
    fn process_token(&mut self, token: Token, _: u64) -> TokenSinkResult<()> {
        use TokenSinkResult::{Continue, RawData};
        if self.failed {
            return Continue;
        }
        if self.stack.len() > 64 || self.stack.last().is_none_or(|f| f.text.len() > 2 * LIMIT) {
            self.failed = true;
            return Continue;
        }
        let parent = self.stack.last_mut().unwrap();
        match token {
            Token::CharacterTokens(data) if !parent.hidden => {
                if parent.literal {
                    parent.text.push_str(&data);
                } else {
                    let value = if parent.text.ends_with(char::is_whitespace) {
                        data.trim_start()
                    } else {
                        &data
                    };
                    escape_fragment(value, &mut parent.text);
                }
            }
            Token::TagToken(tag) => {
                let name = tag.name.as_ref();
                if tag.kind == TagKind::EndTag {
                    self.finish(name);
                    return Continue;
                }
                self.start_table_part(name);
                if self.failed {
                    return Continue;
                }
                let parent = self.stack.last_mut().unwrap();
                let attr = |key: &str| {
                    tag.attrs
                        .iter()
                        .find(|a| a.name.local.as_ref() == key)
                        .map(|a| a.value.as_ref())
                };
                if matches!(
                    name,
                    "br" | "img"
                        | "hr"
                        | "meta"
                        | "link"
                        | "input"
                        | "wbr"
                        | "area"
                        | "base"
                        | "embed"
                        | "col"
                        | "param"
                        | "source"
                        | "track"
                ) {
                    if !parent.hidden {
                        match name {
                            "br" if parent.literal => parent.text.push('\n'),
                            "br" => parent.text.push_str("  \n"),
                            "input" if parent.name == "li" && attr("type") == Some("checkbox") => {
                                parent.task = Some(attr("checked").is_some());
                            }
                            "img" => escape_fragment(attr("alt").unwrap_or(""), &mut parent.text),
                            "hr" => {
                                block(&mut parent.text, "***");
                                self.formatted = true;
                            }
                            _ => {}
                        }
                    }
                    return Continue;
                }
                let cell = if matches!(name, "th" | "td") {
                    let Some(cell) = grid::Cell::from_attrs(|k| attr(k).map(str::to_owned)) else {
                        self.failed = true;
                        return Continue;
                    };
                    cell
                } else {
                    grid::Cell::default()
                };
                let hidden_style = attr("style").is_some_and(|css| {
                    css.split(';').any(|entry| {
                        let Some((key, value)) = entry.split_once(':') else {
                            return false;
                        };
                        let value = value.split('!').next().unwrap_or("").trim();
                        (key.trim().eq_ignore_ascii_case("display")
                            && value.eq_ignore_ascii_case("none"))
                            || (key.trim().eq_ignore_ascii_case("visibility")
                                && value.eq_ignore_ascii_case("hidden"))
                    })
                });
                let hidden = hidden_style
                    || parent.hidden
                    || attr("hidden").is_some()
                    || attr("aria-hidden") == Some("true")
                    || matches!(
                        name,
                        "head"
                            | "script"
                            | "style"
                            | "title"
                            | "noscript"
                            | "iframe"
                            | "svg"
                            | "object"
                            | "template"
                            | "textarea"
                            | "canvas"
                    );
                let literal = parent.literal || matches!(name, "pre" | "code" | "kbd");
                let link = if name == "a" {
                    attr("href").and_then(|v| address(v).ok())
                } else {
                    None
                };
                let number = attr("start")
                    .and_then(|n| n.parse::<usize>().ok())
                    .filter(|n| *n <= 999_999)
                    .unwrap_or(1);
                self.stack.push(Frame {
                    name: name.to_string(),
                    cell,
                    hidden,
                    literal,
                    link,
                    number,
                    ..Default::default()
                });
                match name {
                    "script" => return RawData(RawKind::ScriptData),
                    "style" | "noscript" | "iframe" => return RawData(RawKind::Rawtext),
                    "title" | "textarea" => return RawData(RawKind::Rcdata),
                    _ => {}
                }
            }
            Token::NullCharacterToken => self.failed = true,
            _ => {}
        }
        Continue
    }
}

/// Convert a supplied fragment. The boolean tells automatic paste whether
/// there was useful formatting beyond a plain text clipboard representation.
pub fn html_to_markdown(html: &str) -> Result<HtmlPaste> {
    if html.len() > LIMIT
        || html.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
    {
        return Err(BAD.into());
    }
    let html = html
        .split_once("<!--StartFragment-->")
        .and_then(|(_, part)| part.split_once("<!--EndFragment-->").map(|(s, _)| s))
        .unwrap_or(html);
    let mut q = BufferQueue::default();
    q.push_back(html.into());
    let mut tokenizer = Tokenizer::new(
        Fragment {
            stack: vec![Frame::default()],
            ..Default::default()
        },
        Default::default(),
    );
    let _ = tokenizer.feed(&mut q);
    tokenizer.end();
    let mut sink = tokenizer.sink;
    while !sink.failed && sink.stack.len() > 1 {
        sink.close()?;
    }
    let mut root = sink.stack.pop().ok_or(BAD)?;
    // Some applications export the selected rows without the enclosing table.
    if !root.rows.is_empty() {
        if !root.text.trim().is_empty() {
            return Err(BAD.into());
        }
        let rendered = grid::render(&root.rows)?;
        root.text = rendered.markdown.clone();
        sink.candidate = Some(rendered);
        sink.formatted = true;
    }
    let out = root.text;
    if sink.failed
        || out.trim().is_empty()
        || out.len() > 2 * LIMIT
        || out.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
    {
        return Err(BAD.into());
    }
    let table_tsv = sink
        .candidate
        .filter(|r| r.markdown.trim() == out.trim())
        .map(|r| r.tsv);
    Ok(HtmlPaste {
        markdown: out.trim().to_owned(),
        formatted: sink.formatted,
        table_tsv,
    })
}
