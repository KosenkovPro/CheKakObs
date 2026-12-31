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

impl Embed {
    pub fn requested_view(&self) -> Result<Option<String>> {
        match self {
            Self::File { link, .. } => view_fragment(link),
            Self::Block { .. } => Ok(None),
        }
    }

    /// Retarget just the fragment in a direct, standalone Live Preview embed.
    /// Reference definitions may be shared and must never be edited here.
    pub fn view_anchor_edit(
        &self,
        vault: &Vault,
        note: &crate::Note,
        row: usize,
        path: &str,
        doc: &Document,
        clear: bool,
    ) -> Result<(std::ops::Range<usize>, String)> {
        let stale = "Обновите заметку и базу";
        let Self::File { from, link } = self else {
            return Err(stale.into());
        };
        let name = if clear {
            if !crate::references::address(link).contains('#') {
                return Err(stale.into());
            }
            None
        } else {
            Some(
                doc.link_name()
                    .ok_or("Нужно уникальное имя представления")?,
            )
        };
        let rev = doc.file_revision().ok_or(stale)?;
        if from != &note.path
            || vault.base_changed(path, rev)
            || vault.changed(from, &note.rev)
            || vault.revision(path, doc.source.as_bytes()) != rev
            || vault
                .base_target(from, link)
                .and_then(Result::ok)
                .as_deref()
                != Some(path)
            || (!clear && self.requested_view().ok().flatten().as_deref() == name)
        {
            return Err(stale.into());
        }
        let block = live_bases(&note.text)
            .into_iter()
            .find(|b| b.first == row && b.bind(from) == *self)
            .ok_or(stale)?;
        let line = &note.text[block.header.clone()];
        let raw = line.trim().strip_prefix('!').ok_or(stale)?;
        let (span, offset, target) = crate::graph::visible_links(raw, raw).next().ok_or(stale)?;
        if span != (0..raw.len()) || target != link {
            return Err(stale.into());
        }
        let at = block.header.start + line.len() - line.trim_start().len() + 1 + offset;
        let range = at + crate::references::path_part(target).len()
            ..at + crate::references::address(target).len();
        let fragment = name
            .map(|n| crate::link_format::encode_trail(["", n], !raw.starts_with("[[")))
            .unwrap_or_default();
        let mut candidate = note.text.clone();
        candidate.replace_range(range.clone(), &fragment);
        let updated = live_bases(&candidate)
            .into_iter()
            .find(|b| b.first == row)
            .ok_or(stale)?;
        let def = updated.bind(from);
        if def.requested_view()?.as_deref() != name
            || !matches!(def, Self::File { ref link,.. } if vault.base_target(from,link).and_then(Result::ok).as_deref()==Some(path))
        {
            return Err("Не удалось сохранить адрес представления".into());
        }
        Ok((range, fragment))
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
    pub const MAX_BLOCKS: usize = 8;

    pub(crate) fn is_inline(&self) -> bool {
        matches!(self.definition, Embed::Block { .. })
    }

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

impl LiveQuery {
    // Each live block owns one bit of the editor visibility mask.
    pub const MAX_BLOCKS: usize = u64::BITS as usize;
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
    let html = crate::references::block_html_comments(&mask, body);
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
                if queries.len() < LiveQuery::MAX_BLOCKS {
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
            if result.len() >= LiveBase::MAX_BLOCKS {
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
        } else if result.len() < LiveBase::MAX_BLOCKS
            && line.trim_start().starts_with('!')
            && &mask[header.clone()] == line
            && let content_end = crate::references::block_suffix(line, line, start, &html)
                .map_or(line.len(), |id| id.start)
            && let Some(raw) = line[..content_end].trim().strip_prefix('!')
            && let Some((span, _, target)) = crate::graph::visible_links(raw, raw).next()
            && span == (0..raw.len())
            && let Some(definition) = Embed::file("", target)
        {
            result.push(LiveBase {
                first,
                last: first,
                range: header,
                header: start..start + content_end,
                definition,
            });
        }
        if result.len() == LiveBase::MAX_BLOCKS && queries.len() == LiveQuery::MAX_BLOCKS {
            break;
        }
    }
    (result, queries)
}
