//! Block anchors are proposed in memory and materialized only after selection.
use super::*;
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Debug)]
pub(super) struct Anchor {
    at: usize,
    separate: bool,
    pub(super) rows: Range<usize>,
    fragment: String,
    digest: String,
}
struct Root {
    span: Range<usize>,
    rows: Range<usize>,
    separate: bool,
}
fn roots(text: &str) -> Vec<Root> {
    let body = properties::body(text);
    if text.starts_with("---\n") && body.len() == text.len() {
        return vec![];
    }
    let offset = text.len() - body.len();
    let mut depth = 0;
    let mut previous = 0;
    let mut row = 0;
    let mut out = Vec::new();
    for (event, span) in
        Parser::new_ext(body, Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES).into_offset_iter()
    {
        let tag = match event {
            Event::Start(tag) => {
                depth += 1;
                tag
            }
            Event::End(_) => {
                depth -= 1;
                continue;
            }
            _ => continue,
        };
        if depth != 1 {
            continue;
        }
        let separate = match tag {
            Tag::Paragraph => false,
            Tag::Table(_) | Tag::List(_) | Tag::BlockQuote(_) => true,
            _ => continue,
        };
        let start = offset + span.start;
        let raw = body[span].trim_end_matches(['\r', '\n']);
        if raw.trim().is_empty() {
            continue;
        }
        row += text[previous..start]
            .bytes()
            .filter(|&b| b == b'\n')
            .count();
        previous = start;
        out.push(Root {
            span: start..start + raw.len(),
            rows: row..row + raw.lines().count(),
            separate,
        })
    }
    out
}

/// Select whole source lines, retaining Markdown markers and indentation.
/// The enclosing quote (including callouts), table or fenced block wins
/// over inner paragraphs. Lists select the innermost matching item.
pub fn source_block(text: &str, row: u32) -> Option<Range<usize>> {
    let start = if row == 0 {
        0
    } else {
        text.match_indices('\n').nth(row as usize - 1)?.0 + 1
    };
    let end = start + text[start..].find('\n').unwrap_or(text.len() - start);
    let body = properties::body(text);
    let offset = text.len() - body.len();
    if start < offset {
        return Some(start..end);
    }
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_TASKLISTS;
    let mut selected = start..end;
    for (event, span) in Parser::new_ext(body, options).into_offset_iter() {
        let first = offset + span.start;
        let last = offset + span.end;
        if first > end {
            break;
        }
        if last <= start {
            continue;
        }
        let item = matches!(event, Event::Start(Tag::Item));
        if !item
            && !matches!(
                event,
                Event::Start(
                    Tag::Paragraph
                        | Tag::Heading { .. }
                        | Tag::BlockQuote(_)
                        | Tag::Table(_)
                        | Tag::CodeBlock(_)
                        | Tag::FootnoteDefinition(_)
                        | Tag::HtmlBlock
                ) | Event::DisplayMath(_)
            )
        {
            continue;
        }
        let a = text[..first].rfind('\n').map_or(0, |i| i + 1);
        let b = text[..last].trim_end_matches(['\n', '\r']).len();
        let b = b + text[b..].find('\n').unwrap_or(text.len() - b);
        if a > start || b < end {
            continue;
        }
        if item {
            selected = a..b;
            continue;
        }
        if matches!(event, Event::Start(Tag::Paragraph)) && selected != (start..end) {
            continue;
        }
        return Some(a..b);
    }
    Some(selected)
}

pub(super) fn marked_roots(text: &str) -> Vec<(Range<usize>, bool)> {
    roots(text)
        .into_iter()
        .map(|r| (r.rows, r.separate))
        .collect()
}

pub(super) fn visit_candidates(
    text: &str,
    needle: &str,
    skip: Option<&Range<usize>>,
    target: Option<usize>,
    mut visit: impl FnMut(Anchor, String) -> bool,
) {
    let digest = hash(text.as_bytes());
    let mut ids = text
        .lines()
        .filter_map(references::block_id)
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    let base = text.len() - properties::body(text).len();
    let comments = if text.contains("%%") {
        crate::delimiters::comments(&references::mask_code(text), base)
    } else {
        Vec::new()
    };
    let query = crate::suggest::block_query(needle);
    let limit = 130.max(query.chars().count() + 12);
    for root in roots(text) {
        let s = &text[root.span.clone()];
        let at = root.span.end;
        if target.is_some_and(|row| !root.rows.contains(&row)) {
            continue;
        }
        let hidden = comments
            .get(comments.partition_point(|r| r.end <= root.span.start))
            .is_some_and(|r| r.start < at)
            || s.contains("%%");
        if hidden
            || s.contains("<!--")
            || s.contains("-->")
            || s.ends_with('\\')
            || s.trim_start().starts_with("![[")
            || s.trim_start().starts_with("![")
            || skip.is_some_and(|r| r.start <= at && r.end >= root.span.start)
            || s.lines().any(|line| references::block_id(line).is_some())
            || text[at..]
                .trim_start()
                .lines()
                .next()
                .is_some_and(|l| references::block_id(l) == Some(l.trim()))
        {
            continue;
        }
        let flat = crate::suggest::flat_text(s);
        let Some((label, _)) = crate::suggest::block_excerpt(&flat, &query, limit) else {
            continue;
        };
        let id = fresh_id(&digest, at, &mut ids);
        if !visit(
            Anchor {
                at,
                separate: root.separate,
                rows: root.rows,
                fragment: format!("#{id}"),
                digest: digest.clone(),
            },
            label,
        ) {
            break;
        }
    }
}

pub(crate) fn fresh_id(digest: &str, at: usize, ids: &mut BTreeSet<String>) -> String {
    for salt in 0u64.. {
        let seed = hash(format!("{digest}:{at}:{salt}").as_bytes());
        let id = format!("^{}", &seed[..10]);
        if ids.insert(id.clone()) {
            return id;
        }
    }
    unreachable!()
}

fn block_line(text: &str, row: u32) -> Result<(usize, &str)> {
    let at = if row == 0 {
        0
    } else {
        text.match_indices('\n')
            .nth(row as usize - 1)
            .ok_or("Строка не найдена")?
            .0
            + 1
    };
    templates::check_body_position(text, at)?;
    let line = text[at..].lines().next().ok_or("Выберите непустой блок")?;
    if line.trim().is_empty() {
        return Err("Выберите непустой блок".into());
    }
    let visible = references::mask_code(text);
    let base = text.len() - properties::body(text).len();
    let comments = crate::delimiters::comments(&visible, base);
    if comments
        .iter()
        .any(|r| r.start < at + line.len() && r.end > at)
    {
        return Err("Выберите блок вне комментария".into());
    }
    Ok((at, line))
}

impl Bookmark {
    /// Propose a single ID insertion for a reviewed editor bookmark.
    /// The caller must compare the original editor snapshot again before applying.
    pub fn plan_block_id(
        path: &str,
        text: &str,
        first: usize,
        last: usize,
    ) -> Result<(Self, usize, String)> {
        let row = u32::try_from(first).map_err(|_| "Строка не найдена")?;
        let (at, line) = block_line(text, row)?;
        if first > last || Self::marked_block(path, text, first, first).is_some() {
            return Err("Выберите один блок без идентификатора".into());
        }
        let anchor = anchor_for_row(text, first, at, line)?;
        if !anchor.rows.contains(&first) || !anchor.rows.contains(&last) {
            return Err("Выделите текст в пределах одного блока".into());
        }
        let marker = anchor.insertion(text)?;
        let mark = Self::Block {
            path: path.into(),
            id: anchor.fragment[1..].into(),
        };
        Ok((mark, anchor.at, marker))
    }
}

pub struct ClipboardBlock {
    pub link: String,
    pub insertion: Option<(usize, String)>,
}

impl Vault {
    /// Prepare a clipboard value and optional edit against the same editor
    /// snapshot. No file writes and no clipboard changes on resolution failure.
    pub fn clipboard_block(
        &self,
        path: &str,
        text: &str,
        row: u32,
        last: u32,
        markdown: bool,
        embed: bool,
    ) -> Result<ClipboardBlock> {
        let (at, line) = block_line(text, row)?;
        let mut preview = std::borrow::Cow::Borrowed(text);
        let mut insertion = None;
        let marker = Bookmark::block(path, text, row as usize)
            .or_else(|_| Bookmark::reading_target(path, text, row));
        let mark = if let Ok(existing @ Bookmark::Block { .. }) = marker {
            existing
        } else {
            let anchor = anchor_for_row(text, row as usize, at, line)?;
            let marker = anchor.insertion(text)?;
            preview.to_mut().insert_str(anchor.at, &marker);
            insertion = Some((anchor.at, marker));
            Bookmark::Block {
                path: path.to_owned(),
                id: anchor.fragment[1..].to_owned(),
            }
        };
        let Bookmark::Block { id, .. } = &mark else {
            return Err("Не найден идентификатор блока".into());
        };
        let marker_line = line.trim() == id && row == last;
        let target = references::fragment_range(&preview, &format!("#{id}"))
            .ok_or("Не удалось проверить ссылку на блок")?;
        if !marker_line && (!target.contains(&(row as usize)) || !target.contains(&(last as usize)))
        {
            return Err("Выделите текст в пределах одного блока".into());
        }
        let mut link = self.clipboard_fragment(&mark, &preview, markdown)?;
        if embed {
            link.insert(0, '!');
        }
        Ok(ClipboardBlock { link, insertion })
    }
}

fn anchor_for_row(text: &str, row: usize, at: usize, line: &str) -> Result<Anchor> {
    let message = "Не удалось однозначно определить блок. Выберите абзац или пункт списка";
    let body = properties::body(text);
    let base = text.len() - body.len();
    let end = at + line.len();
    let mut blocks = Vec::new();
    references::scan_code(text, Some(&mut blocks));
    if let Some(block) = blocks.iter().find(|b| (b.start..b.end).contains(&row)) {
        let outer = source_block(text, row as u32).ok_or(message)?;
        if text[outer.end..]
            .trim_start()
            .lines()
            .next()
            .is_some_and(|line| references::block_id(line) == Some(line.trim()))
        {
            return Err("Проверьте существующий идентификатор блока кода".into());
        }
        let raw = &text[outer.clone()];
        let opening = raw.lines().next().ok_or(message)?.trim_start_matches(' ');
        let delim = opening.chars().next().ok_or(message)?;
        let count = opening.chars().take_while(|&c| c == delim).count();
        let closing = raw.lines().last().ok_or(message)?;
        let trimmed = closing.trim_start_matches(' ').trim_end();
        if block.start + 1 >= block.end
            || !matches!(delim, '`' | '~')
            || count < 3
            || closing.len() - closing.trim_start_matches(' ').len() > 3
            || trimmed.len() < count
            || !trimmed.chars().all(|c| c == delim)
        {
            return Err("Выберите закрытый блок кода верхнего уровня".into());
        }
        let digest = hash(text.as_bytes());
        let mut ids = text
            .lines()
            .filter_map(references::block_id)
            .map(str::to_owned)
            .collect();
        let fragment = format!("#{}", fresh_id(&digest, outer.end, &mut ids));
        return Ok(Anchor {
            at: outer.end,
            separate: true,
            rows: block.start..block.end,
            fragment,
            digest,
        });
    }
    if line.contains("%%") || line.contains("<!--") || line.contains("-->") {
        return Err(message.into());
    }
    // A standalone Markdown list item can carry its own marker without
    // changing the target of an existing marker on the entire list.
    for (event, span) in Parser::new_ext(
        body,
        Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_MATH,
    )
    .into_offset_iter()
    {
        let start = base + span.start;
        if start > end {
            break;
        }
        if start < at || !matches!(event, Event::Start(Tag::Item)) {
            continue;
        }
        if !text[at..start].trim().is_empty()
            || line.trim_end().ends_with('\\')
            || references::block_id(line).is_some()
        {
            break;
        }
        let digest = hash(text.as_bytes());
        let mut ids = text
            .lines()
            .filter_map(references::block_id)
            .map(str::to_owned)
            .collect();
        let pos = at + line.trim_end().len();
        let fragment = format!("#{}", fresh_id(&digest, pos, &mut ids));
        let anchor = Anchor {
            at: pos,
            separate: false,
            rows: row..row + 1,
            fragment,
            digest,
        };
        if anchor.insertion(text).is_ok() {
            return Ok(anchor);
        }
        break;
    }
    let mut found = None;
    visit_candidates(text, "", None, Some(row), |anchor, _| {
        found = Some(anchor);
        false
    });
    found.ok_or_else(|| message.into())
}
impl Anchor {
    pub(super) fn fragment(&self) -> &str {
        &self.fragment
    }
    pub(super) fn matches(&self, text: &str) -> bool {
        hash(text.as_bytes()) == self.digest
    }
    pub(super) fn preview(&self, text: &str) -> Result<(usize, String)> {
        Ok((self.at, self.insertion(text)?))
    }

    fn insertion(&self, text: &str) -> Result<String> {
        if !self.matches(text) {
            return Err("Блок изменился · выберите его заново".into());
        }
        let id = &self.fragment[1..];
        let marker = if self.separate {
            let tail = &text[self.at..];
            let gap = if tail.starts_with("\n\n") || tail.is_empty() {
                ""
            } else {
                "\n"
            };
            format!("\n\n{id}{gap}")
        } else {
            format!(" {id}")
        };
        let mut check = text.to_owned();
        check.insert_str(self.at, &marker);
        if references::fragment_range(&check, &self.fragment) != Some(self.rows.clone()) {
            return Err("Не удалось проверить границы блока".into());
        }
        Ok(marker)
    }
}

pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub cursor: usize,
    pub pair: Option<Pair>,
}
impl Edit {
    pub(super) fn prepare(
        v: &Vault,
        source: &Note,
        draft: &str,
        range: Range<usize>,
        link: String,
        target: &str,
        anchor: Option<&Anchor>,
    ) -> Result<Self> {
        if draft.get(range.clone()).is_none() {
            return Err("Позиция ссылки изменилась".into());
        }
        let mut edit = Self {
            cursor: range.start + link.len(),
            range,
            text: link,
            pair: None,
        };
        let Some(anchor) = anchor else {
            return Ok(edit);
        };
        if source.path == target {
            let marker = anchor.insertion(draft)?;
            if anchor.at < edit.range.start {
                edit.text = format!(
                    "{marker}{}{}",
                    &draft[anchor.at..edit.range.start],
                    edit.text
                );
                edit.cursor += marker.len();
                edit.range.start = anchor.at;
            } else if anchor.at >= edit.range.end {
                edit.text.push_str(&draft[edit.range.end..anchor.at]);
                edit.text.push_str(&marker);
                edit.range.end = anchor.at;
            } else {
                return Err("Нельзя вставить ссылку внутрь этого блока".into());
            }
            let mut final_text = draft.to_owned();
            final_text.replace_range(edit.range.clone(), &edit.text);
            if references::fragment_range(&final_text, &anchor.fragment)
                != Some(anchor.rows.clone())
            {
                return Err("После вставки изменились границы блока".into());
            }
        } else {
            if source.text != draft || v.changed(&source.path, &source.rev) {
                return Err("Сначала сохраните исходную заметку".into());
            }
            let dest = v.read(target)?;
            let marker = anchor.insertion(&dest.text)?;
            edit.pair = Some(Pair {
                source: Patch::new(v, source, edit.range.clone(), edit.text.clone())?,
                target: Patch::new(v, &dest, anchor.at..anchor.at, marker)?,
                applied: false,
            })
        }
        Ok(edit)
    }
}

struct Patch {
    path: String,
    before: String,
    after: String,
    at: usize,
    removed: String,
    inserted: String,
}
impl Patch {
    fn new(v: &Vault, n: &Note, range: Range<usize>, inserted: String) -> Result<Self> {
        let mut text = n.text.clone();
        let removed = text[range.clone()].to_owned();
        text.replace_range(range.clone(), &inserted);
        let after = v.revision(&n.path, n.encoded(&text)?.as_bytes());
        Ok(Self {
            path: n.path.clone(),
            before: n.rev.clone(),
            after,
            at: range.start,
            removed,
            inserted,
        })
    }
    fn rev(&self, applied: bool) -> &str {
        if applied { &self.after } else { &self.before }
    }
    fn write(&self, v: &Vault, apply: bool, other: &Patch, other_applied: bool) -> Result<Note> {
        let mut n = v.read(&self.path)?;
        let (old, new) = if apply {
            (&self.removed, &self.inserted)
        } else {
            (&self.inserted, &self.removed)
        };
        let range = self.at..self.at + old.len();
        if n.rev != self.rev(!apply) || n.text.get(range.clone()) != Some(old) {
            return Err(format!("Конфликт · {}", self.path));
        }
        n.text.replace_range(range, new);
        n.rev = v.save_checked(&self.path, &n.rev, |_| {
            if v.changed(&other.path, other.rev(other_applied)) {
                return Err(format!("Конфликт · {}", other.path));
            }
            n.encoded(&n.text)
        })?;
        n.links = links(&n.text);
        Ok(n)
    }
}
/// Apply the marker first, undo the reference first. A failed second write
/// only rolls back the first when its exact resulting revision still exists.
pub struct Pair {
    source: Patch,
    target: Patch,
    applied: bool,
}
impl Pair {
    pub fn from(&self) -> &str {
        &self.source.path
    }
    pub fn target(&self) -> &str {
        &self.target.path
    }
    pub fn applied(&self) -> bool {
        self.applied
    }
    pub fn matches_source(&self, v: &Vault, n: &Note, text: &str, after: bool) -> bool {
        n.path == self.source.path
            && n.encoded(text)
                .is_ok_and(|bytes| v.revision(&n.path, bytes.as_bytes()) == self.source.rev(after))
    }
    /// Preflight before saving a source draft or dispatching a history action.
    /// toggle still checks both revisions at write time.
    pub fn check_destination(&self, v: &Vault) -> Result<()> {
        access::writable(&v.checked(&self.target.path)?)?;
        if v.changed(&self.target.path, self.target.rev(self.applied)) {
            return Err(format!("Конфликт · {}", self.target.path));
        }
        Ok(())
    }
    pub fn toggle(&mut self, v: &Vault) -> Result<(Note, Note)> {
        let apply = !self.applied;
        let (first, second) = if apply {
            (&self.target, &self.source)
        } else {
            (&self.source, &self.target)
        };
        for file in [first, second] {
            access::writable(&v.checked(&file.path)?)?;
            if v.changed(&file.path, file.rev(self.applied)) {
                return Err(format!("Конфликт · {}", file.path));
            }
        }
        let a = first.write(v, apply, second, !apply)?;
        let b = match second.write(v, apply, first, apply) {
            Ok(n) => n,
            Err(e) => {
                if let Err(rollback) = first.write(v, !apply, second, !apply) {
                    return Err(format!(
                        "{e} · проверьте историю {} · {rollback}",
                        first.path
                    ));
                }
                return Err(e);
            }
        };
        self.applied = apply;
        Ok(if apply { (b, a) } else { (a, b) })
    }
}
