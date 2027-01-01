//! Number operations on source lines. See https://vimhelp.org/change.txt.html#CTRL-A
use super::*;
const LIMIT: usize = 1024 * 1024;

struct Number<'a> {
    range: Range<usize>,
    radix: u32,
    digits: &'a str,
    prefix: &'a str,
}

impl<'a> Number<'a> {
    // Scan from the beginning so a cursor inside a hex literal still
    // addresses the entire number. Only ASCII bytes form token boundaries.
    fn find(line: &'a str, cursor: usize) -> Option<Self> {
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if !bytes[i].is_ascii_digit() {
                i += 1;
                continue;
            }
            let start = i;
            let mut radix = match bytes.get(i..i + 3) {
                Some([b'0', b'x' | b'X', d]) if d.is_ascii_hexdigit() => 16,
                Some([b'0', b'b' | b'B', b'0' | b'1']) => 2,
                _ => 10,
            };
            if radix != 10 {
                i += 2;
            }
            let digits_start = i;
            while i < bytes.len() && (bytes[i] as char).is_digit(radix) {
                i += 1;
            }
            if i <= cursor {
                continue;
            }
            let digits = &line[digits_start..i];
            if radix == 10
                && digits.len() > 1
                && digits.starts_with('0')
                && digits.bytes().all(|d| d <= b'7')
            {
                radix = 8;
            }
            let negative = radix == 10 && start > 0 && bytes[start - 1] == b'-';
            let left = start - usize::from(negative);
            return Some(Self {
                range: left..i,
                radix,
                digits,
                prefix: &line[left..digits_start],
            });
        }
        None
    }

    fn changed(&self, delta: i64) -> Option<String> {
        let value = u64::from_str_radix(self.digits, self.radix).ok()?;
        let width = if self.digits.starts_with('0') {
            self.digits.len()
        } else {
            0
        };
        if self.radix == 10 {
            let signed = if self.prefix == "-" {
                -i128::from(value)
            } else {
                i128::from(value)
            };
            let next = i64::try_from(signed).ok()?.checked_add(delta)?;
            let sign = if next < 0 { "-" } else { "" };
            return Some(format!("{sign}{:0width$}", next.unsigned_abs()));
        }
        let next = value.checked_add_signed(delta)?;
        let prefix = self.prefix;
        let result = match self.radix {
            2 => format!("{prefix}{next:0width$b}"),
            8 => format!("0{next:0pad$o}", pad = width.saturating_sub(1)),
            16 => {
                let upper = self
                    .digits
                    .bytes()
                    .rev()
                    .find(u8::is_ascii_alphabetic)
                    .map_or(prefix == "0X", |b| b.is_ascii_uppercase());
                if upper {
                    format!("{prefix}{next:0width$X}")
                } else {
                    format!("{prefix}{next:0width$x}")
                }
            }
            _ => return None,
        };
        Some(result)
    }
}

// Return one contiguous edit for undo and MCP. Lines without a number
// neither consume a step nor change the text between replacements.
fn rewrite(
    text: &str,
    cursor: usize,
    delta: i64,
    sequential: bool,
) -> Option<(Range<usize>, String)> {
    let mut first = None;
    let mut last = 0;
    let mut output = String::new();
    let mut offset = 0;
    let mut step = delta;
    for line in text.split_inclusive('\n') {
        if let Some(number) = Number::find(line, cursor.saturating_sub(offset)) {
            let start = offset + number.range.start;
            if first.is_some() {
                output.push_str(&text[last..start]);
            } else {
                first = Some(start);
            }
            output.push_str(&number.changed(step)?);
            if output.len() > LIMIT {
                return None;
            }
            last = offset + number.range.end;
            if sequential {
                step = step.checked_add(delta)?;
            }
        }
        offset += line.len();
    }
    Some((first?..last, output))
}

impl State {
    pub(super) fn change_numbers(&mut self, s: &Source, delta: i64, sequential: bool) -> Action {
        let at = s.0.cursor().max(s.first());
        let visual = self.visual.is_some();
        let scope = if visual {
            self.command_range(s)
        } else {
            if !s.0.selected_range().is_empty() {
                return Action::None;
            }
            s.start(s.row(at))..s.end(s.row(at))
        };
        if scope.start < s.first() || scope.len() > LIMIT {
            return Action::None;
        }
        let text = s.rope().slice(scope.clone()).to_string();
        let cursor = if visual { 0 } else { at - scope.start };
        let Some((range, text)) = rewrite(&text, cursor, delta, sequential) else {
            return Action::None;
        };
        let range = scope.start + range.start..scope.start + range.end;
        let at = if visual {
            range.start
        } else {
            range.start + text.len() - 1
        };
        let edit = vault::FormatEdit {
            range,
            text,
            selections: vec![],
        };
        if !edit.body_only(&s.0.value()) {
            return Action::None;
        }
        self.visual = None;
        Action::Replace(edit.range, edit.text, at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_inside_literal_and_signed_decimal() {
        let line = "🐈 42 № 0x00FF / -10";
        let (r, text) = rewrite(line, line.find("FF").unwrap(), 1, false).unwrap();
        assert_eq!(&line[r], "0x00FF");
        assert_eq!(text, "0x0100");
        assert_eq!(rewrite(line, line.len() - 1, 11, false).unwrap().1, "1");
        assert!(rewrite(line, line.len(), 1, false).is_none());
    }
    #[test]
    fn visual_steps_skip_empty_rows_and_refuse_partial_overflow() {
        let text = "a 0b001 5\nнет\nb 007\nc 009";
        let (r, after) = rewrite(text, 0, 1, true).unwrap();
        assert_eq!(&text[r], "0b001 5\nнет\nb 007\nc 009");
        assert_eq!(after, "0b010 5\nнет\nb 011\nc 012");
        assert!(rewrite("a 2\nb 0x00", 0, -1, false).is_none());
    }
}
