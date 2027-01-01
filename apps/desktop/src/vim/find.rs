//! In-line Vim searches use the typed grapheme, not the physical command key.
use super::*;

impl State {
    pub(super) fn awaiting_literal(&self) -> bool {
        self.pending.ends_with(['f', 'F', 't', 'T', 'r'])
    }

    pub(super) fn literal(&mut self, s: &Source, text: &str) -> Action {
        let mut prefix = std::mem::take(&mut self.pending);
        let Some(key) = prefix.pop() else {
            return Action::None;
        };
        if text.len() > 128 || text.contains(char::is_control) || text.graphemes(true).count() != 1
        {
            return Action::None;
        }
        let (op, _, _, n) = parse_prefix(&prefix);
        if key == 'r' {
            return self.replace_character(s, text, n);
        }
        self.find(s, key, text, op, n, false)
    }

    pub(super) fn find(
        &mut self,
        s: &Source,
        key: char,
        text: &str,
        op: Option<char>,
        mut n: usize,
        repeat: bool,
    ) -> Action {
        let start = self
            .visual
            .map_or_else(|| s.0.cursor().max(s.first()), |(_, head, _)| head);
        let row = s.row(start);
        let forward = key.is_ascii_lowercase();
        let till = matches!(key, 'T' | 't');
        use unicode_normalization::UnicodeNormalization;
        let end = s.end(row);
        let first = s.start(row);
        let line = s.rope().slice(first..end).to_string();
        let needle = text.nfc().collect::<String>();
        let mut glyphs = line.grapheme_indices(true);
        // Iterate graphemes once, including joined emoji. NFC comparison never
        // changes the byte range used for the actual source edit.
        loop {
            let item = if forward {
                glyphs.next()
            } else {
                glyphs.next_back()
            };
            let Some((offset, glyph)) = item else {
                return Action::None;
            };
            let at = first + offset;
            if (if forward { at <= start } else { at >= start })
                || (glyph != text
                    && (glyph.is_ascii() && text.is_ascii() || !glyph.nfc().eq(needle.chars())))
            {
                continue;
            }
            let target = if till { s.step(at, !forward) } else { at };
            // Repeating t/T must skip the delimiter just reached.
            if repeat && till && target == start {
                continue;
            }
            n -= 1;
            if n != 0 {
                continue;
            }
            if !repeat {
                self.last_find = Some((key, text.to_owned()));
            }
            if let Some(op) = op {
                let range = if matches!(op, '<' | '>') {
                    s.lines(start, target)
                } else {
                    start.min(target)..s.step(start.max(target), true).min(end)
                };
                return self.operate(s, op, range, matches!(op, '<' | '>'));
            }
            if let Some((anchor, _, lines)) = self.visual {
                return self.select(s, anchor, target, lines);
            }
            return cursor(target);
        }
    }

    fn replace_character(&mut self, s: &Source, text: &str, n: usize) -> Action {
        if self.visual.is_some() {
            let range = self.command_range(s);
            if range.start < s.first() || range.is_empty() {
                return Action::None;
            }
            let old = s.rope().slice(range.clone()).to_string();
            let mut out = String::new();
            for g in old.graphemes(true) {
                let replacement = if g.contains('\n') { g } else { text };
                if out.len() + replacement.len() > 16 * 1024 * 1024 {
                    return Action::None;
                }
                out.push_str(replacement);
            }
            self.visual = None;
            let at = range.start;
            return Action::Replace(range, out, at);
        }
        let at = s.0.cursor().max(s.first());
        let limit = s.end(s.row(at));
        let mut end = at;
        for _ in 0..n {
            if end >= limit {
                return Action::None;
            }
            end = s.step(end, true);
        }
        Action::Replace(at..end, text.repeat(n), at + text.len() * (n - 1))
    }
}
