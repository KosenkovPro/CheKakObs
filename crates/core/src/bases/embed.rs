use super::{Document, Result, Vault, view_fragment};
use std::sync::Arc;

/// Resolving a file or evaluating a block is deferred until the reader is visible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Embed {
    File { from: String, link: String },
    Block { from: String, source: Arc<str> },
}
impl Embed {
    pub(crate) fn file(from: &str, link: &str) -> Option<Self> {
        let name = crate::references::path_part(link).trim();
        if name.contains("://")
            || !percent_encoding::percent_decode_str(name)
                .decode_utf8()
                .ok()?
                .to_ascii_lowercase()
                .ends_with(".base")
        {
            return None;
        }
        Some(Self::File {
            from: from.into(),
            link: link.into(),
        })
    }
    pub fn load(
        &self,
        vault: &Vault,
        selected: Option<usize>,
        cancelled: impl Fn() -> bool,
    ) -> Result<(Option<String>, usize, Document)> {
        if cancelled() {
            return Err("Загрузка отменена".into());
        }
        match self {
            Self::Block { from, source } => {
                let index = selected.unwrap_or(0);
                Ok((
                    None,
                    index,
                    vault.source_in(source.to_string(), index, Some(from), cancelled)?,
                ))
            }
            Self::File { from, link } => {
                let path = vault.base_target(from, link).ok_or("База не найдена")??;
                let name = if selected.is_none() {
                    view_fragment(link)?
                } else {
                    None
                };
                let (index, doc) = vault.base_in(
                    &path,
                    selected.unwrap_or(0),
                    name.as_deref(),
                    from,
                    cancelled,
                )?;
                Ok((Some(path), index, doc))
            }
        }
    }
}

impl Vault {
    /// Prepare a resolvable embed before committing the new file. The editor
    /// applies the returned insertion as one undoable change.
    pub fn create_embedded_base(
        &mut self,
        path: &str,
        note: &crate::Note,
        text: &str,
        at: usize,
        format: crate::LinkFormat,
    ) -> Result<String> {
        if self.assets.contains(path) || !path.to_ascii_lowercase().ends_with(".base") {
            return Err("Нужен новый путь .base".into());
        }
        self.entry_destination(path)?;
        if !text.is_char_boundary(at) {
            return Err("Проверьте положение курсора".into());
        }
        crate::templates::check_body_position(text, at)?;
        let mut probe = text.to_owned();
        probe.insert(at, '!');
        if crate::references::mask_code(&probe).as_bytes().get(at) != Some(&b'!') {
            return Err("Поместите курсор вне блока кода".into());
        }
        // new_link checks ambiguity against the prospective attachment index.
        self.assets.insert(path.into());
        let link = self.new_link(&note.path, path, "", None, format);
        self.assets.remove(path);
        let link = link?;
        let mut insert = String::new();
        if at > 0 && !text[..at].ends_with('\n') {
            insert.push('\n')
        }
        insert.push('!');
        insert.push_str(&link);
        if !text[at..].starts_with('\n') {
            insert.push('\n')
        }
        let mut next = text.to_owned();
        next.insert_str(at, &insert);
        self.buffer_revision(note, &next)?;
        if self.changed(&note.path, &note.rev) {
            return Err("Заметка изменилась на диске. Проверьте её перед вставкой".into());
        }
        self.create_base(path)?;
        Ok(insert)
    }
}

#[derive(Debug)]
pub struct LiveBase {
    pub first: usize,
    pub last: usize,
    pub header: std::ops::Range<usize>,
    pub range: std::ops::Range<usize>,
    definition: Embed,
}
impl LiveBase {
    pub fn bind(&self, owner: &str) -> Embed {
        let mut def = self.definition.clone();
        let (Embed::File { from, .. } | Embed::Block { from, .. }) = &mut def;
        *from = owner.into();
        def
    }
}

pub struct LiveQuery {
    pub first: usize,
    pub last: usize,
    pub header: std::ops::Range<usize>,
    pub range: std::ops::Range<usize>,
    pub code: crate::CodeHeader,
}

pub fn live_bases(text: &str) -> Vec<LiveBase> {
    live_blocks(text).0
}

/// Parse both projected block kinds in one pass. An incomplete fence always
/// remains editable, even when the Markdown parser closes it at EOF.
pub fn live_blocks(text: &str) -> (Vec<LiveBase>, Vec<LiveQuery>) {
    if !text.contains("base") && !text.contains('!') && !text.contains("query") {
        return Default::default();
    }
    let mut queries = vec![];
    let body = text.len() - crate::properties::body(text).len();
    let mut blocks = vec![];
    let mask = crate::references::scan_code(text, Some(&mut blocks));
    let mut blocks = blocks
        .into_iter()
        .filter(|b| matches!(b.language.as_str(), "base" | "query"))
        .peekable();
    let mut result = vec![];
    let mut offset = 0;
    for (first, line) in text.lines().enumerate() {
        let start = offset;
        offset +=
            line.len() + 1 + usize::from(text.as_bytes().get(start + line.len()) == Some(&b'\r'));
        if start < body {
            continue;
        }
        let header = start..start + line.len();
        if let Some(b) = blocks.next_if(|b| b.start == first) {
            let open = line.trim_start();
            let Some(ch @ ('`' | '~')) = open.chars().next() else {
                continue;
            };
            let n = open.len() - open.trim_start_matches(ch).len();
            if n < 3 || b.end <= first + 1 {
                continue;
            }
            let Some(close) = text[offset..].lines().nth(b.end - first - 2) else {
                continue;
            };
            let end = close.trim();
            if end.len() < n || !end.trim_matches(ch).is_empty() {
                continue;
            }
            let len = text[start..]
                .split_inclusive('\n')
                .take(b.end - first)
                .map(str::len)
                .sum::<usize>();
            let end = start
                + text[start..start + len]
                    .trim_end_matches(['\r', '\n'])
                    .len();
            if b.language == "query" {
                if queries.len() < 16 {
                    queries.push(LiveQuery {
                        first,
                        last: b.end - 1,
                        header,
                        range: start..end,
                        code: crate::CodeHeader {
                            diagram: None,
                            source_row: first as u32,
                            language: b.language,
                            contents: b.text.into(),
                        },
                    });
                }
                continue;
            }
            if result.len() >= 8 {
                continue;
            }
            result.push(LiveBase {
                first,
                last: b.end - 1,
                header,
                range: start..end,
                definition: Embed::Block {
                    from: String::new(),
                    source: b.text.into(),
                },
            });
        } else if result.len() < 8
            && let Some(raw) = line.trim().strip_prefix('!')
            && &mask[header.clone()] == line
            && let Some((span, _, target)) = crate::graph::visible_links(raw, raw).next()
            && span == (0..raw.len())
            && let Some(definition) = Embed::file("", target)
        {
            result.push(LiveBase {
                first,
                last: first,
                range: header.clone(),
                header,
                definition,
            });
        }
        if result.len() == 8 && queries.len() == 16 {
            break;
        }
    }
    (result, queries)
}
