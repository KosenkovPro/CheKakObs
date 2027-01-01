use super::*;
use crate::{DocumentKind, NoteLock, err};

/// A review is tied to the exact revision-bound plan. Unknown field values
/// are read from the Canvas and are never serialized to the rename journal.
pub struct CanvasReview {
    token: String,
    pages: Vec<(String, String)>,
}
impl CanvasReview {
    pub fn plan_token(&self) -> &str {
        &self.token
    }

    pub fn pages(&self) -> &[(String, String)] {
        &self.pages
    }
    pub(super) fn check(&self, plan: &RenamePlan, reviewed: usize) -> Result<()> {
        if self.token != plan.token() || reviewed != self.pages.len() {
            return Err("Проверьте все страницы дополнительных полей Canvas".into());
        }
        Ok(())
    }
}

const INVALID: &str = "Не удалось проверить разметку тегов Canvas";

// Translate offsets in the normalized editor string into exact source bytes.
// The JSON cursor has already checked the syntax and the decoded value.
fn field_edits(
    raw: &str,
    text: &str,
    original: &str,
    bom: usize,
    base: Option<usize>,
    rename: (&str, &str),
    remaining: &mut usize,
) -> Result<Vec<Change>> {
    let mut pos = base.unwrap_or_default() + 1;
    let mut offset = 0;
    let mut chars = original.char_indices().peekable();
    let mut seek = |want: usize| -> Result<usize> {
        while let Some(&(i, c)) = chars.peek() {
            if i >= bom && offset >= want {
                break;
            }
            chars.next();
            if raw.as_bytes().get(pos) == Some(&b'\\') {
                pos += if raw.as_bytes().get(pos + 1) == Some(&b'u') {
                    if c.len_utf16() == 2 { 12 } else { 6 }
                } else {
                    2
                };
            } else {
                pos += c.len_utf8();
            }
            if i >= bom && !(c == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n')) {
                offset += c.len_utf8();
            }
        }
        if offset != want {
            return Err(INVALID.into());
        }
        Ok(pos)
    };
    let mut patches = Vec::new();
    visit_changes(text, rename.0, rename.1, |span, edit| {
        base.ok_or("Тег в адресе или пути карточки нельзя переименовать")?;
        let begin = seek(span.start)?;
        let end = seek(span.end)?;
        let old = raw.get(begin..end).ok_or(INVALID)?;
        let decoded: String = serde_json::from_str(&format!("\"{old}\"")).map_err(err)?;
        if decoded != edit.old {
            return Err(INVALID.into());
        }
        let encoded = serde_json::to_string(&edit.new).map_err(err)?;
        // Even if all original tokens shrink, the sum of the new encoded
        // tokens alone cannot exceed the limit for the finished Canvas.
        *remaining = remaining
            .checked_sub(encoded.len() - 2)
            .ok_or("Холст больше 8 МиБ")?;
        patches.push(Change {
            ordinal: begin,
            row: 0,
            old: old.into(),
            new: encoded[1..encoded.len() - 1].into(),
        });
        Ok(())
    })?;
    Ok(patches)
}

fn restore(raw: &str, edits: &[Change]) -> Result<String> {
    let mut result = String::new();
    let mut pos = 0usize;
    for edit in edits {
        let gap = edit.ordinal.checked_sub(result.len()).ok_or(INVALID)?;
        let begin = pos.checked_add(gap).ok_or(INVALID)?;
        result.push_str(raw.get(pos..begin).ok_or(INVALID)?);
        if !raw.get(begin..).is_some_and(|s| s.starts_with(&edit.new)) {
            return Err(INVALID.into());
        }
        result.push_str(&edit.old);
        pos = begin + edit.new.len();
    }
    result.push_str(&raw[pos..]);
    Ok(result)
}

struct Patch {
    file: File,
    next: String,
    pages: Vec<String>,
}

impl Vault {
    fn canvas_tag_patch(
        &self,
        path: &str,
        raw: &str,
        from: &str,
        to: &str,
    ) -> Result<Option<Patch>> {
        let mut edits = Vec::new();
        let mut remaining = crate::board::CANVAS_LIMIT;
        let plan = self.patch_tag_fields(path, raw, |text, original, bom, span| {
            let patches = field_edits(
                raw,
                text,
                original,
                bom,
                span.as_ref().map(|r| r.start),
                (from, to),
                &mut remaining,
            )?;
            if patches.is_empty() {
                return Ok(None);
            }
            let span = span.ok_or(INVALID)?;
            let mut at = span.start;
            let mut literal = String::new();
            for patch in &patches {
                literal.push_str(raw.get(at..patch.ordinal).ok_or(INVALID)?);
                literal.push_str(&patch.new);
                at = patch.ordinal + patch.old.len();
            }
            literal.push_str(raw.get(at..span.end).ok_or(INVALID)?);
            edits.extend(patches);
            Ok(Some(literal))
        })?;
        let Some((next, pages)) = plan else {
            return Ok(None);
        };
        edits.sort_by_key(|e| e.ordinal);
        let mut row = 0;
        let mut at = 0;
        for edit in &mut edits {
            row += raw
                .get(at..edit.ordinal)
                .ok_or(INVALID)?
                .bytes()
                .filter(|b| *b == b'\n')
                .count();
            edit.row = row;
            at = edit.ordinal;
        }
        if restore(&next, &edits)? != raw {
            return Err(INVALID.into());
        }
        let file = File {
            path: path.into(),
            before: self.revision(path, raw.as_bytes()),
            after: self.revision(path, next.as_bytes()),
            edits,
        };
        Ok(Some(Patch { file, next, pages }))
    }

    pub(super) fn plan_tag_canvas(&self, path: &str, from: &str, to: &str) -> Result<Option<File>> {
        let raw = String::from_utf8(self.board_bytes(path)?).map_err(err)?;
        Ok(self.canvas_tag_patch(path, &raw, from, to)?.map(|p| p.file))
    }

    fn checked_tag_canvas(&self, plan: &RenamePlan, file: &File) -> Result<(Patch, String, bool)> {
        let path = &file.path;
        let bytes = self.board_bytes(path)?;
        let rev = self.revision(path, &bytes);
        let raw = String::from_utf8(bytes).map_err(err)?;
        let applied = rev == file.after;
        let original = if applied {
            restore(&raw, &file.edits)?
        } else if rev == file.before {
            raw
        } else {
            return Err(format!("Холст изменился · {path}"));
        };
        let patch = self
            .canvas_tag_patch(path, &original, &plan.from.to_lowercase(), &plan.to)?
            .ok_or(INVALID)?;
        if patch.file != *file {
            return Err(INVALID.into());
        }
        Ok((patch, original, applied))
    }

    pub fn review_tag_canvases(&self, plan: &RenamePlan) -> Result<CanvasReview> {
        let mut pages = Vec::new();
        for path in &plan.canvases {
            let i = plan
                .files
                .binary_search_by(|f| f.path.cmp(path))
                .map_err(|_| INVALID)?;
            let (patch, _, _) = self.checked_tag_canvas(plan, &plan.files[i])?;
            pages.extend(patch.pages.into_iter().map(|page| (path.clone(), page)));
        }
        Ok(CanvasReview {
            token: plan.token(),
            pages,
        })
    }

    pub(super) fn claim_tag_file(&self, file: &File, claims: &mut Claims) -> Result<()> {
        if !self.is_board(&file.path) {
            return self.claim_notes([&file.path].into(), claims);
        }
        let full = self.checked_entry(&file.path)?;
        if let Some(lock) = claims.get(&file.path) {
            lock.verify(&full)?;
        } else {
            claims.insert(file.path.clone(), NoteLock::acquire(&full)?);
        }
        Ok(())
    }

    pub(super) fn write_tag_canvas(
        &self,
        file: &File,
        plan: &RenamePlan,
        undo: bool,
        claims: &mut Claims,
    ) -> Result<()> {
        let (patch, original, applied) = self.checked_tag_canvas(plan, file)?;
        if undo && !applied {
            return Ok(());
        }
        if !undo && applied {
            return Err(INVALID.into());
        }
        let (rev, next) = if undo {
            (&file.after, original)
        } else {
            (&file.before, patch.next)
        };
        let claim = claims.get_mut(&file.path).ok_or(INVALID)?;
        self.write_document(&file.path, rev, Some(claim), DocumentKind::Canvas, |_| {
            Ok(next)
        })?;
        Ok(())
    }
}
