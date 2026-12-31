use super::*;

impl Source<'_> {
    pub(super) fn partner(&self, at: usize) -> Option<usize> {
        let target = self.2.with_brackets(self.0, |index| {
            index.partner_from(at..self.end(self.row(at)))
        })?;
        (target >= self.first() && self.step(self.step(target, true), false) == target)
            .then_some(target)
    }

    pub(super) fn object(
        &self,
        at: usize,
        key: char,
        around: bool,
        count: usize,
    ) -> Option<Range<usize>> {
        let open = match key {
            'w' | 'W' => return self.word_object(at, around, count, key == 'W'),
            '(' | ')' | 'b' => '(',
            '[' | ']' => '[',
            '{' | '}' | 'B' => '{',
            '"' | '\'' | '`' if count == 1 => return self.quoted(at, key, around),
            _ => return None,
        };
        let pair = self.2.with_brackets(self.0, |index| {
            index
                .enclosing(at)
                .filter(|r| {
                    r.start >= self.first()
                        && self.rope().slice(r.start..).chars().next() == Some(open)
                })
                .nth(count.checked_sub(1)?)
        })?;
        // Never split combining marks or other grapheme extensions on punctuation.
        if self.step(pair.start, true) != pair.start + 1
            || self.step(pair.end - 1, true) != pair.end
            || self.step(pair.start + 1, false) != pair.start
            || self.step(pair.end, false) != pair.end - 1
        {
            return None;
        }
        Some(if around {
            pair
        } else {
            pair.start + 1..pair.end - 1
        })
    }

    fn quoted(&self, at: usize, quote: char, around: bool) -> Option<Range<usize>> {
        let row = self.row(at);
        let start = self.start(row);
        let end = self.end(row);
        if end - start > 128 * 1024 {
            return None;
        }
        let line = self.rope().slice(start..end).to_string();
        let cursor = at - start;
        let mut opening = None;
        let mut escaped = false;
        for (i, glyph) in line.grapheme_indices(true) {
            if escaped {
                escaped = false;
                continue;
            }
            if glyph == "\\" {
                escaped = true;
                continue;
            }
            if glyph.len() != 1 || glyph.as_bytes()[0] != quote as u8 {
                continue;
            }
            let left = &line[..i];
            let right = &line[i + 1..];
            if quote == '\''
                && left.ends_with(char::is_alphanumeric)
                && right.starts_with(char::is_alphanumeric)
            {
                continue;
            }
            // Only single backticks. A fence or multi-tick span isn't a pair
            // of adjacent empty strings.
            if quote == '`' && (left.ends_with(quote) || right.starts_with(quote)) {
                return None;
            }
            let Some(first) = opening.take() else {
                opening = Some(i);
                continue;
            };
            if cursor > i {
                continue;
            }
            if !around {
                return Some(start + first + 1..start + i);
            }
            let mut a = first;
            let mut b = i + 1;
            let spaces = |c: char| matches!(c, ' ' | '\t');
            b += right.len() - right.trim_start_matches(spaces).len();
            if b == i + 1 {
                a = line[..a].trim_end_matches(spaces).len();
            }
            return Some(start + a..start + b);
        }
        None
    }
}
