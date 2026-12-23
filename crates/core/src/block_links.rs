//! Block anchors are proposed in memory and materialized only after selection.
use super::*;
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Debug)]
pub(super) struct Anchor {
    at: usize,
    separate: bool,
    rows: Range<usize>,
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
        let raw = body[span].trim_end_matches('\n');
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

pub(super) fn marked_rows(text: &str, end: usize, separate: bool) -> Option<Range<usize>> {
    roots(text)
        .into_iter()
        .find(|r| r.rows.end == end && (separate || !r.separate))
        .map(|r| r.rows)
}

pub(super) fn candidates(
    text: &str,
    needle: &str,
    skip: Option<&Range<usize>>,
) -> Vec<(Anchor, String)> {
    let mut result = Vec::new();
    let digest = hash(text.as_bytes());
    let mut ids = text
        .lines()
        .filter_map(references::block_id)
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    let mut comment = false;
    let mut last = 0;
    for root in roots(text) {
        let s = &text[root.span.clone()];
        let at = root.span.end;
        comment ^= text[last..root.span.start].matches("%%").count() % 2 == 1;
        let hidden = comment || s.contains("%%");
        comment ^= s.matches("%%").count() % 2 == 1;
        last = at;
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
            || !s.to_lowercase().contains(needle)
        {
            continue;
        }
        let mut salt = 0;
        let id = loop {
            let seed = hash(format!("{digest}:{at}:{salt}").as_bytes());
            let id = format!("^{}", &seed[..10]);
            if ids.insert(id.clone()) {
                break id;
            }
            salt += 1
        };
        let label = s
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(130)
            .collect::<String>();
        result.push((
            Anchor {
                at,
                separate: root.separate,
                rows: root.rows,
                fragment: format!("#{id}"),
                digest: digest.clone(),
            },
            label,
        ));
        if result.len() == 100 {
            break;
        }
    }
    result
}
impl Anchor {
    pub(super) fn fragment(&self) -> &str {
        &self.fragment
    }
    pub(super) fn matches(&self, text: &str) -> bool {
        hash(text.as_bytes()) == self.digest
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
