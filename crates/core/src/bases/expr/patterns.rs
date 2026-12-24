//! Regex literals are compiled once, never interpreted as executable code.
use super::{
    Result, Value,
    collections::{ITEMS, LARGE, size},
};
use regex::{Captures, Regex, RegexBuilder};

pub(super) fn operand(previous: Option<&str>) -> bool {
    matches!(
        previous,
        None | Some(
            "(" | "["
                | ","
                | "!"
                | "+"
                | "-"
                | "*"
                | "/"
                | "%"
                | "=="
                | "!="
                | "<"
                | ">"
                | "<="
                | ">="
                | "&&"
                | "||"
        )
    )
}

pub(super) fn literal(source: &str) -> Result<&str> {
    let (mut escaped, mut class) = (false, false);
    for (i, c) in source.char_indices().skip(1) {
        if matches!(c, '\n' | '\r') {
            break;
        }
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            '/' if !class => {
                let tail = &source[i + 1..];
                let end = tail
                    .find(|c: char| !c.is_ascii_alphabetic())
                    .unwrap_or(tail.len());
                return Ok(&source[..i + 1 + end]);
            }
            _ => {}
        }
    }
    Err("Не закрыто регулярное выражение".into())
}

#[derive(Debug)]
pub(in crate::bases) struct Pattern {
    re: Regex,
    global: bool,
}
fn charge(work: &mut usize, len: usize) -> Result<()> {
    *work = work
        .checked_sub(len + 1)
        .ok_or("Превышен лимит поиска в формуле")?;
    Ok(())
}

impl Pattern {
    pub(super) fn compile(token: &str) -> Result<Self> {
        let (body, flags) = token[1..].rsplit_once('/').ok_or("Нет конца выражения")?;
        for (i, c) in flags.char_indices() {
            if !matches!(c, 'g' | 'i' | 'm' | 's' | 'u') || flags[..i].contains(c) {
                return Err(format!("Недопустимый флаг регулярного выражения · {c}"));
            }
        }
        let re = RegexBuilder::new(body)
            .size_limit(512 * 1024)
            .dfa_size_limit(256 * 1024)
            .nest_limit(48)
            .case_insensitive(flags.contains('i'))
            .multi_line(flags.contains('m'))
            .dot_matches_new_line(flags.contains('s'))
            .build()
            .map_err(|e| format!("Ошибка регулярного выражения · {e}"))?;
        if re.captures_len() > 100 {
            return Err("Допускается до 99 групп захвата".into());
        }
        Ok(Self {
            re,
            global: flags.contains('g'),
        })
    }

    pub(super) fn matches(&self, value: Value, work: &mut usize) -> Result<Value> {
        if value.is_null() {
            return Ok(false.into());
        }
        let text = value.as_str().ok_or("Для matches нужна строка")?;
        charge(work, text.len())?;
        Ok(self.re.is_match(text).into())
    }

    pub(super) fn apply(
        &self,
        op: &str,
        input: Value,
        extra: Option<Value>,
        budget: usize,
        work: &mut usize,
    ) -> Result<Value> {
        if input.is_null() {
            return Ok(Value::Null);
        }
        let text = input
            .as_str()
            .ok_or("Для регулярного выражения нужна строка")?;
        let mut out = Output {
            budget,
            ..Default::default()
        };
        let replacement = if op == "replace" {
            Some(
                extra
                    .as_ref()
                    .and_then(Value::as_str)
                    .ok_or("Для замены нужна строка")?,
            )
        } else {
            out.limit = extra.as_ref().map(size).transpose()?.unwrap_or(usize::MAX);
            if out.limit == 0 {
                return Ok(Value::Array(vec![]));
            }
            None
        };
        let (mut last, mut at) = (0, 0);
        // Charge the maximum scanned suffix, including unsuccessful alternatives.
        while at <= text.len() {
            charge(work, text.len() - at)?;
            let Some(caps) = self.re.captures_at(text, at) else {
                break;
            };
            let m = caps.get(0).expect("whole match");
            if let Some(template) = replacement {
                out.push(&text[last..m.start()])?;
                charge(work, template.len())?;
                out.expand(template, &caps, text)?;
                last = m.end();
                if !self.global {
                    break;
                }
            } else if m.is_empty() && text.is_empty() {
                return Ok(Value::Array(vec![]));
            } else if !m.is_empty() || (m.start() != last && m.end() != text.len()) {
                out.part(Some(&text[last..m.start()]))?;
                for capture in caps.iter().skip(1) {
                    out.part(capture.map(|v| v.as_str()))?;
                }
                if out.parts.len() == out.limit {
                    return Ok(Value::Array(out.parts));
                }
                last = m.end();
            }
            at = m.end();
            if m.is_empty() {
                let Some(next) = text[at..].chars().next() else {
                    break;
                };
                at += next.len_utf8();
            }
        }
        if replacement.is_some() {
            out.push(&text[last..])?;
            Ok(out.text.into())
        } else {
            out.part(Some(&text[last..]))?;
            Ok(Value::Array(out.parts))
        }
    }
}

#[derive(Default)]
struct Output {
    budget: usize,
    text: String,
    parts: Vec<Value>,
    limit: usize,
}
impl Output {
    fn push(&mut self, s: &str) -> Result<()> {
        self.budget = self.budget.checked_sub(s.len()).ok_or(LARGE)?;
        self.text.push_str(s);
        Ok(())
    }
    fn part(&mut self, s: Option<&str>) -> Result<()> {
        if self.parts.len() == self.limit {
            return Ok(());
        }
        if self.parts.len() >= ITEMS {
            return Err(LARGE.into());
        }
        self.budget = self
            .budget
            .checked_sub(16 + s.map_or(0, str::len))
            .ok_or(LARGE)?;
        self.parts.push(Value::from(s));
        Ok(())
    }
    fn expand(&mut self, mut rest: &str, caps: &Captures<'_>, text: &str) -> Result<()> {
        let whole = caps.get(0).expect("whole match");
        while let Some((before, after)) = rest.split_once('$') {
            self.push(before)?;
            rest = after;
            let Some(&next) = after.as_bytes().first() else {
                return self.push("$");
            };
            let mut used = 1;
            let piece = match next {
                b'$' => "$",
                b'&' => whole.as_str(),
                96 => &text[..whole.start()],
                b'\'' => &text[whole.end()..],
                b'0'..=b'9' => {
                    let mut n = (next - b'0') as usize;
                    if let Some(&second) = after.as_bytes().get(1).filter(|c| c.is_ascii_digit()) {
                        let pair = n * 10 + (second - b'0') as usize;
                        if pair > 0 && pair < caps.len() {
                            n = pair;
                            used = 2;
                        }
                    }
                    if n == 0 || n >= caps.len() {
                        self.push("$")?;
                        continue;
                    }
                    caps.get(n).map_or("", |v| v.as_str())
                }
                _ => {
                    self.push("$")?;
                    continue;
                }
            };
            self.push(piece)?;
            rest = &after[used..];
        }
        self.push(rest)
    }
}
