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

impl Source<'_> {
    fn blank(&self, row: usize) -> bool {
        self.indent(row) == self.end(row)
    }

    pub(super) fn paragraph(&self, at: usize, forward: bool, count: usize) -> usize {
        let first = self.row(self.first());
        let last = self.row(self.last());
        let mut row = self.row(at);
        for _ in 0..count {
            if forward {
                while row < last && self.blank(row) {
                    row += 1;
                }
                while row < last && !self.blank(row) {
                    row += 1;
                }
                if row == last && !self.blank(row) {
                    return self.last();
                }
            } else {
                while row > first && self.blank(row) {
                    row -= 1;
                }
                while row > first && !self.blank(row) {
                    row -= 1;
                }
                if row == first {
                    break;
                }
            }
        }
        self.start(row)
    }

    pub(super) fn paragraph_object(&self, at: usize, around: bool, n: usize) -> (usize, usize) {
        let first = self.row(self.first());
        let last = self.row(self.last());
        let mut begin = self.row(at);
        let mut end = begin;
        let blank = self.blank(begin);
        while begin > first && self.blank(begin - 1) == blank {
            begin -= 1;
        }
        for i in 0..n {
            if i > 0 {
                while end < last && self.blank(end + 1) {
                    end += 1;
                }
                if end == last {
                    break;
                }
                end += 1;
            }
            if self.blank(end) {
                while end < last && self.blank(end + 1) {
                    end += 1;
                }
                if !around || end == last {
                    continue;
                }
                end += 1;
            }
            while end < last && !self.blank(end + 1) {
                end += 1;
            }
        }
        if around && !blank {
            if end == last {
                while begin > first && self.blank(begin - 1) {
                    begin -= 1;
                }
            } else {
                while end < last && self.blank(end + 1) {
                    end += 1;
                }
            }
        }
        (self.start(begin), self.start(end))
    }

    pub(super) fn previous_end(&self, mut at: usize, big: bool, n: usize) -> usize {
        for _ in 0..n {
            if at == self.first() {
                break;
            }
            let class = self.word_class(at, big);
            while at > self.first() && self.word_class(self.step(at, false), big) == class {
                at = self.step(at, false);
            }
            while at > self.first() && self.class(self.step(at, false)) == 0 {
                at = self.step(at, false);
            }
            at = self.step(at, false);
        }
        at
    }

    pub(super) fn last_nonblank(&self, row: usize) -> usize {
        let start = self.start(row);
        let mut end = self.end(row);
        while end > start {
            end = self.step(end, false);
            if self.class(end) != 0 {
                return end;
            }
        }
        start
    }
}
