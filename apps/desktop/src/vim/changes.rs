use super::*;

// Counts on the two sides of an operator multiply. Case operators use two
// keys but keep their actual spelling while waiting for a motion or object.
pub(super) fn parse_prefix(prefix: &str) -> (Option<char>, usize, bool, usize) {
    let tail = prefix.trim_start_matches(|c: char| c.is_ascii_digit());
    let left = prefix[..prefix.len() - tail.len()]
        .parse::<usize>()
        .unwrap_or(0);
    let tail = tail.strip_prefix('g').unwrap_or(tail);
    let op = tail.chars().next();
    let right = tail.get(1..).and_then(|v| v.parse::<usize>().ok());
    let n = left
        .max(1)
        .saturating_mul(right.unwrap_or(1))
        .clamp(1, 9999);
    (op, left, left != 0 || right.is_some(), n)
}

impl Source<'_> {
    pub(super) fn change_case(&self, op: char, range: Range<usize>, advance: bool) -> Action {
        if range.is_empty() || range.start < self.first() || range.end > self.last() {
            return Action::None;
        }
        let old = self.rope().slice(range.clone()).to_string();
        let text = match op {
            'U' => old.to_uppercase(),
            'u' => old.to_lowercase(),
            _ => {
                let mut out = String::with_capacity(old.len());
                for c in old.chars() {
                    if c.is_lowercase() {
                        out.extend(c.to_uppercase());
                    } else if c.is_uppercase() {
                        out.extend(c.to_lowercase());
                    } else {
                        out.push(c);
                    }
                }
                out
            }
        };
        let mut at = range.start;
        if advance {
            at += if range.end == self.end(self.row(range.start)) {
                text.grapheme_indices(true)
                    .next_back()
                    .map_or(0, |(i, _)| i)
            } else {
                text.len()
            };
        }
        if old == text {
            return cursor(at);
        }
        Action::Replace(range, text, at)
    }
}

impl State {
    pub(super) fn put(&mut self, s: &Source, key: char, count: usize) -> Action {
        let Some((saved, linewise)) = self.registers.read() else {
            return Action::None;
        };
        // Counted puts are one undo transaction. Limit expansion before allocation.
        if count > 1 && (saved.len() + 1).saturating_mul(count) > 16 * 1024 * 1024 {
            return Action::None;
        }
        let mut text = if *linewise {
            let mut out = String::new();
            for i in 0..count {
                if i != 0 {
                    out.push('\n');
                }
                out.push_str(saved);
            }
            out
        } else {
            saved.repeat(count)
        };
        let linewise = *linewise;
        let at = s.0.cursor().max(s.first());
        let row = s.row(at);
        let mut offset = 0;
        let range = if let Some((_, _, lines)) = self.visual {
            let range = self.command_range(s);
            if range.start < s.first() || range.end > s.last() {
                return Action::None;
            }
            let mut old = s.rope().slice(range.clone()).to_string();
            if lines {
                if old.ends_with('\n') {
                    old.pop();
                    text.push('\n');
                }
            } else if linewise {
                text.insert(0, '\n');
                text.push('\n');
                offset = 1;
            }
            if key == 'p' {
                self.registers.clear_choice();
                self.registers.save('d', old, lines);
            }
            self.visual = None;
            range
        } else if linewise {
            let pos = if key == 'p' {
                text.insert(0, '\n');
                offset = 1;
                s.end(row)
            } else {
                text.push('\n');
                s.start(row)
            };
            pos..pos
        } else {
            let pos = if key == 'p' {
                s.step(at, true).min(s.end(row))
            } else {
                at
            };
            pos..pos
        };
        if linewise {
            offset += text[offset..]
                .bytes()
                .take_while(|b| matches!(b, b' ' | b'\t'))
                .count();
        } else if !text.contains('\n') {
            offset = text
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i);
        }
        let caret = range.start + offset;
        Action::Replace(range, text, caret)
    }
}
