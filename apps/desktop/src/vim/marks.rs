//! Per-editor Vim positions follow committed edits, never IME preedit.
use super::*;
use gpui_component::input::InputEditsEvent;
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub(super) struct Marks {
    source: Option<Rope>,
    positions: BTreeMap<char, usize>,
    visual_lines: bool,
    visual_reversed: bool,
}

impl Marks {
    pub(super) fn observe(editor: &Entity<EditorState>, cx: &mut Context<Desk>) {
        cx.subscribe(editor, |desk, editor, event: &InputEditsEvent, cx| {
            let Some(tab) = desk.tabs.iter_mut().find(|t| t.e == editor) else {
                return;
            };
            let marks = &mut tab.vim.marks;
            if marks.positions.is_empty() {
                return;
            }
            for (edit, after) in event.edits() {
                let Some(before) = marks.source.as_ref() else {
                    break;
                };
                let (mut start, mut end, mut new_end) =
                    (edit.start_byte, edit.old_end_byte, edit.new_end_byte);
                if start > end
                    || start > new_end
                    || end > before.len()
                    || new_end > after.len()
                    || before.len() - end != after.len() - new_end
                {
                    *marks = Self::default();
                    break;
                }
                // IME commits may be reported as a whole-buffer replacement.
                if start == 0 && end == before.len() && new_end == after.len() {
                    start = before
                        .chars()
                        .zip(after.chars())
                        .take_while(|(a, b)| a == b)
                        .map(|(a, _)| a.len_utf8())
                        .sum();
                    for (a, b) in before
                        .chars_at(end)
                        .reversed()
                        .zip(after.chars_at(new_end).reversed())
                    {
                        if end <= start || new_end <= start || a != b {
                            break;
                        }
                        end -= a.len_utf8();
                        new_end -= b.len_utf8();
                    }
                }
                // An inclusive upper endpoint follows the last replacement
                // grapheme. visible() will snap a combining suffix to its base.
                let last = if new_end > start && marks.positions.contains_key(&'>') {
                    after
                        .chars_at(new_end)
                        .reversed()
                        .next()
                        .map_or(start, |c| new_end - c.len_utf8())
                } else {
                    start
                };
                marks.remap(start, end, new_end, last);
                marks.source = Some(after.clone());
            }
            cx.notify();
        })
        .detach();
    }

    fn remap(&mut self, start: usize, end: usize, new_end: usize, last: usize) {
        for (&name, pos) in &mut self.positions {
            if *pos >= end {
                *pos = new_end + (*pos - end);
            } else if *pos >= start {
                *pos = if name == '>' { last } else { start };
            }
        }
    }

    pub(super) fn save_area(&mut self, s: &Source, (a, b, lines): (usize, usize, bool)) {
        let (lo, hi) = if lines {
            (s.start(s.row(a.min(b))), s.line_end(s.row(a.max(b))))
        } else {
            (a.min(b), a.max(b))
        };
        self.set(s.0, '<', lo);
        self.set(s.0, '>', hi);
        self.visual_lines = lines;
        self.visual_reversed = a > b;
    }

    pub(super) fn area(&self, field: &EditorState) -> Option<(usize, usize, bool)> {
        if !self.positions.contains_key(&'<') {
            return None;
        }
        let mut lo = None;
        let mut hi = None;
        for (name, pos) in self.visible(field) {
            match name {
                '<' => lo = Some(pos),
                '>' => hi = Some(pos),
                _ => continue,
            }
            if lo.is_some() && hi.is_some() {
                break;
            }
        }
        let (lo, hi) = (lo?, hi?);
        if lo > hi {
            return None;
        }
        Some(if self.visual_reversed {
            (hi, lo, self.visual_lines)
        } else {
            (lo, hi, self.visual_lines)
        })
    }

    pub(super) fn remove(&mut self, names: &str) -> bool {
        let mut drop = [false; 26];
        if names == "!" {
            drop.fill(true);
        } else {
            let mut keys = names
                .bytes()
                .filter(|b| !b.is_ascii_whitespace())
                .peekable();
            if keys.peek().is_none() {
                return false;
            }
            while let Some(first) = keys.next() {
                if !first.is_ascii_lowercase() {
                    return false;
                }
                let last = if keys.next_if_eq(&b'-').is_some() {
                    let Some(last) = keys
                        .next()
                        .filter(|b| b.is_ascii_lowercase() && *b >= first)
                    else {
                        return false;
                    };
                    last
                } else {
                    first
                };
                drop[usize::from(first - b'a')..=usize::from(last - b'a')].fill(true);
            }
        }
        self.positions
            .retain(|name, _| !name.is_ascii_lowercase() || !drop[(*name as u8 - b'a') as usize]);
        if self.positions.is_empty() {
            self.source = None;
        }
        true
    }

    fn current(&self, field: &EditorState) -> bool {
        self.source
            .as_ref()
            .is_some_and(|s| ropes_are_instances(s, field.committed_text()))
    }

    pub(super) fn set(&mut self, field: &EditorState, name: char, at: usize) {
        if !self.current(field) {
            self.positions.clear();
        }
        self.source = Some(field.text().clone());
        self.positions.insert(name, at);
    }

    pub(super) fn visible<'a>(
        &'a self,
        field: &'a EditorState,
    ) -> impl Iterator<Item = (char, usize)> + 'a {
        let active = self.current(field) && !field.is_composing();
        self.positions.iter().filter_map(move |(&name, &at)| {
            if !active
                || at < field.visible_start()
                || at > field.text().len()
                || field.text().try_slice(..at).is_err()
            {
                return None;
            }
            // A combining character can join its preceding grapheme after an edit.
            let pos = if at == field.text().len() {
                at
            } else {
                field.source_grapheme_step(field.source_grapheme_step(at, true), false)
            };
            (pos >= field.visible_start()).then_some((name, pos))
        })
    }
}

impl State {
    pub(super) fn mark_command(&mut self, s: &Source, prefix: &str, key: char) -> Action {
        let at = self
            .visual
            .map_or(s.0.cursor().max(s.first()), |(_, h, _)| h);
        if prefix == "m" {
            if !key.is_ascii_lowercase() {
                return Action::None;
            }
            self.marks.set(s.0, key, at);
            return Action::Select(s.0.selected_range(), s.0.is_selection_reversed());
        }
        let line = prefix.ends_with('\'');
        let name = if matches!(key, '\'' | '`') { '\'' } else { key };
        let Some(pos) = self
            .marks
            .visible(s.0)
            .find_map(|(k, pos)| (k == name).then_some(pos))
        else {
            return Action::None;
        };
        let target = if line { s.indent(s.row(pos)) } else { pos };
        let (op, _, _, _) = parse_prefix(&prefix[..prefix.len() - 1]);
        if let Some(op) = op {
            let lines = line || matches!(op, '<' | '>');
            let range = if lines {
                s.lines(at, target)
            } else {
                at.min(target)..at.max(target)
            };
            if range.is_empty() && !lines {
                return Action::None;
            }
            return self.operate(s, op, range, lines);
        }
        self.marks.set(s.0, '\'', at);
        if let Some((a, _, lines)) = self.visual {
            self.select(s, a, target, lines)
        } else {
            cursor(target)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Marks;

    #[test]
    fn visual_end_follows_replacement_while_local_marks_keep_left_bias() {
        let mut marks = Marks::default();
        marks.positions.extend([('<', 3), ('>', 7), ('a', 5)]);
        marks.remap(3, 8, 11, 7);
        assert_eq!(marks.positions[&'<'], 3);
        assert_eq!(marks.positions[&'>'], 7);
        assert_eq!(marks.positions[&'a'], 3);
        marks.remap(0, 0, 2, 0);
        assert_eq!(marks.positions[&'<'], 5);
        assert_eq!(marks.positions[&'>'], 9);
        marks.remap(5, 13, 5, 5);
        assert_eq!(marks.positions[&'>'], 5);
        assert!(marks.remove("!"));
        assert_eq!(marks.positions.len(), 2);
    }
}
