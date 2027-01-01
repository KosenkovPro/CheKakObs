//! Repeat semantic edits at the current cursor. Never replay native input or
//! reuse an absolute range from the previous editor revision.
use super::*;
use sha2::{Digest, Sha256};

// Keep the shape, never the old offsets or the selected text. In a
// multi-line character selection the final column is relative to line start.
#[derive(Clone, Copy)]
struct Shape {
    rows: usize,
    lines: bool,
    tail: usize,
    newline: bool,
}

fn tail_head(text: &str, count: usize) -> Option<usize> {
    text.grapheme_indices(true)
        .take(count)
        .last()
        .map(|(pos, _)| pos)
}

impl Shape {
    fn capture(s: &Source, (a, b, lines): (usize, usize, bool)) -> Option<Self> {
        let start = a.min(b);
        let last = a.max(b);
        if start < s.first() || last > s.last() {
            return None;
        }
        let row = s.row(last);
        let rows = row - s.row(start);
        let newline = last == s.end(row) && last < s.last();
        let tail = if lines || newline {
            0
        } else {
            let from = s.start(row).max(start);
            let text = s.rope().try_slice(from..s.step(last, true)).ok()?;
            if text.len() > 1024 * 1024 {
                return None;
            }
            text.to_string().graphemes(true).count()
        };
        Some(Self {
            rows,
            lines,
            tail,
            newline,
        })
    }

    fn restore(self, s: &Source) -> Option<(usize, usize, bool)> {
        let start = s.0.cursor().max(s.first());
        let row = s.row(start).checked_add(self.rows)?;
        if row > s.row(s.last()) {
            return None;
        }
        let from = s.start(row).max(start);
        let end = s.end(row);
        let head = if self.lines {
            from
        } else if self.newline {
            if end == s.last() {
                return None;
            }
            end
        } else {
            let text = s.rope().try_slice(from..end).ok()?;
            if text.len() > 1024 * 1024 {
                return None;
            }
            from + tail_head(&text.to_string(), self.tail)?
        };
        Some((start, head, self.lines))
    }
}

#[derive(Clone)]
pub(super) struct Change {
    shape: Option<Shape>,
    register: Option<char>,
    prefix: String,
    key: char,
    literal: Option<String>,
    pub(super) inserted: Option<Arc<str>>,
}
#[derive(Clone)]
pub(super) struct Recording {
    change: Change,
    baseline: Option<(Rope, usize, usize)>,
    opened_with_edit: bool,
}
impl Recording {
    pub(super) fn begin(&mut self, e: &EditorState) {
        if self.baseline.is_none() && e.selection_summary().0 == 1 && e.selected_range().is_empty()
        {
            self.baseline = Some((e.text().clone(), e.cursor(), e.visible_start()));
        }
    }

    fn finish(mut self, s: &Source) -> Option<Change> {
        let (original, at, first) = self.baseline.take()?;
        let n = s.last().checked_sub(original.len())?;
        if first != s.first()
            || at < first
            || n > 1024 * 1024
            || (n == 0 && !self.opened_with_edit)
            || s.0.selection_summary().0 != 1
            || !s.0.selected_range().is_empty()
            || s.0.cursor() != at + n
        {
            return None;
        }
        // Refuse to turn edits elsewhere (including concurrent updates) into
        // text to be pasted on the next dot.
        let current = s.rope();
        if !current
            .try_slice(..at)
            .ok()?
            .chars()
            .eq(original.slice(..at).chars())
            || !current
                .try_slice(at + n..)
                .ok()?
                .chars()
                .eq(original.slice(at..).chars())
        {
            return None;
        }
        self.change.inserted = Some(current.try_slice(at..at + n).ok()?.to_string().into());
        Some(self.change)
    }
}

impl State {
    pub(super) fn hash_repeat(&self, hash: &mut Sha256) {
        hash.update([u8::from(self.recording.is_some())]);
        if let Some(change) = &self.last_edit {
            hash.update([1, change.prefix.len() as u8, change.key as u8]);
            hash.update([change.register.map_or(0, |name| name as u8)]);
            hash.update(change.prefix.as_bytes());
            if let Some(shape) = change.shape {
                hash.update([1, shape.lines as u8, shape.newline as u8]);
                hash.update(shape.rows.to_le_bytes());
                hash.update(shape.tail.to_le_bytes());
            } else {
                hash.update([0]);
            }
            for value in [change.literal.as_deref(), change.inserted.as_deref()] {
                hash.update([u8::from(value.is_some())]);
                if let Some(v) = value {
                    hash.update(Sha256::digest(v.as_bytes()));
                }
            }
        } else {
            hash.update([0]);
        }
    }

    pub(super) fn apply_single(&mut self, s: &Source, key: char, literal: Option<&str>) -> Action {
        let previous_area = self.visual;
        let action = self.apply_key(s, key, literal);
        if let Some(area) = previous_area
            && self.visual.is_none()
        {
            self.marks.save_area(s, area);
        }
        action
    }

    fn apply_key(&mut self, s: &Source, key: char, literal: Option<&str>) -> Action {
        if key == '\x1b' {
            if let Some(record) = self.recording.take() {
                self.last_edit = record.finish(s);
            }
            return self.command(s, key);
        }
        if literal.is_none() && self.register_key(key) {
            return Action::None;
        }
        let keep_column = matches!(
            key,
            'j' | 'k' | '\x04' | '\x15' | '\x06' | '\x02' | '1'..='9'
        ) || (key == 'g' && !self.pending.ends_with('g'))
            || (key == '0' && !self.pending.is_empty());
        if literal.is_some() || !keep_column {
            self.column = None;
        }
        let plain = self.visual.is_none() && s.0.selected_range().is_empty();
        if key == '.'
            && literal.is_none()
            && plain
            && self.pending.bytes().all(|b| b.is_ascii_digit())
        {
            return self.repeat_change(s);
        }
        let visual = self.visual;
        let register = self.registers.selected;
        let prefix = self.pending.clone();
        let action = if let Some(value) = literal {
            self.literal(s, value)
        } else {
            self.command(s, key)
        };
        if self.pending.is_empty() {
            self.registers.clear_choice();
        }
        let changed = matches!(action, Action::Replace(..));
        if changed || self.insert {
            self.last_edit = None;
            self.recording = None;
            let shape = visual.and_then(|area| Shape::capture(s, area));
            if plain || shape.is_some() {
                let change = Change {
                    shape,
                    register,
                    prefix,
                    key,
                    literal: literal.map(str::to_owned),
                    inserted: None,
                };
                if self.insert {
                    self.recording = Some(Recording {
                        change,
                        baseline: None,
                        opened_with_edit: changed,
                    });
                } else {
                    self.last_edit = Some(change);
                }
            }
        }
        action
    }

    fn repeat_change(&mut self, s: &Source) -> Action {
        let count = std::mem::take(&mut self.pending);
        let choice = self.registers.selected.take();
        let Some(mut change) = self.last_edit.clone() else {
            return Action::None;
        };
        if !count.is_empty() {
            let op = change
                .prefix
                .trim_start_matches(|c: char| c.is_ascii_digit());
            change.prefix = format!("{count}{op}");
        }
        let mut next = self.clone();
        change.register = choice.or_else(|| match change.register {
            Some(name @ '1'..='8') if matches!(change.key, 'p' | 'P') => {
                Some(char::from(name as u8 + 1))
            }
            other => other,
        });
        if let Some(shape) = change.shape {
            let Some(area) = shape.restore(s) else {
                return Action::None;
            };
            next.marks.save_area(s, area);
            next.visual = Some(area);
        }
        next.registers.selected = change.register;
        next.pending = change.prefix.clone();
        let action = if let Some(value) = &change.literal {
            next.literal(s, value)
        } else {
            next.command(s, change.key)
        };
        let action = if let Some(added) = &change.inserted {
            if !next.insert {
                return Action::None;
            }
            let (range, mut text, caret) = match action {
                Action::Replace(range, text, at) => (range, text, at),
                Action::Select(range, false) if range.is_empty() => {
                    let at = range.start;
                    (range, String::new(), at)
                }
                _ => return Action::None,
            };
            let Some(pos) = caret
                .checked_sub(range.start)
                .filter(|p| text.is_char_boundary(*p))
            else {
                return Action::None;
            };
            text.insert_str(pos, added);
            let at = caret
                + added
                    .grapheme_indices(true)
                    .next_back()
                    .map_or(0, |(i, _)| i);
            next.insert = false;
            Action::Replace(range, text, at)
        } else {
            action
        };
        let Action::Replace(range, text, at) = action else {
            return Action::None;
        };
        let edit = vault::FormatEdit {
            range,
            text,
            selections: Vec::new(),
        };
        if edit.range.start < s.first() || !edit.body_only(&s.0.value()) {
            return Action::None;
        }
        next.registers.clear_choice();
        next.last_edit = Some(change);
        *self = next;
        Action::Replace(edit.range, edit.text, at)
    }
}

#[cfg(test)]
mod tests {
    use super::tail_head;

    #[test]
    fn visual_repeat_counts_clusters_and_clips_at_line_end() {
        let line = "ёе\u{301}👩‍💻x";
        assert_eq!(tail_head(line, 1), Some(0));
        assert_eq!(tail_head(line, 3), Some("ёе\u{301}".len()));
        assert_eq!(tail_head(line, 9), Some(line.len() - 1));
        assert_eq!(tail_head("", 2), None);
        assert_eq!(tail_head(line, 0), None);
    }
}
