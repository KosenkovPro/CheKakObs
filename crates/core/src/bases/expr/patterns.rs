//! Regex literals are compiled once, never interpreted as executable code.
use super::{
    Result, Value,
    collections::{ITEMS, LARGE, size},
};
use crate::search::context::{Context, formula_regex};
use regex::{Captures, Regex};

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
    pub(super) source: String,
    re: Engine,
    global: bool,
    named: bool,
}

#[derive(Debug)]
enum Engine {
    Plain(Regex),
    Context(Box<Context>),
}

impl Engine {
    fn captures_at<'a>(&self, text: &'a str, at: usize) -> Option<(Captures<'a>, usize)> {
        match self {
            Self::Plain(re) => Some((re.captures_at(text, at)?, 0)),
            // Group one is the consuming body, excluding the assertions.
            Self::Context(context) => Some((context.captures_at(text, at)?, 1)),
        }
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        match self {
            Self::Plain(re) => re.capture_names(),
            Self::Context(context) => context.capture_names(),
        }
        .flatten()
    }

    fn captures_len(&self) -> usize {
        match self {
            Self::Plain(re) => re.captures_len(),
            Self::Context(context) => context.capture_count(),
        }
    }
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
        let re = formula_regex(body, flags);
        let re = match re {
            Ok(regex) => Engine::Plain(regex),
            Err(_)
                if ["(?<=", "(?<!", "(?=", "(?!"]
                    .iter()
                    .any(|s| body.contains(s)) =>
            {
                Engine::Context(Box::new(
                    Context::formula(body, flags).map_err(str::to_owned)?,
                ))
            }
            Err(e) => return Err(format!("Ошибка регулярного выражения · {e}")),
        };
        if re.captures_len() > 100 {
            return Err("Допускается до 99 групп захвата".into());
        }
        let named = re.names().next().is_some();
        Ok(Self {
            source: token.to_owned(),
            named,
            re,
            global: flags.contains('g'),
        })
    }

    pub(super) fn replacement_keys(&self) -> Vec<String> {
        self.re
            .names()
            .map(|name| format!("$<{name}>"))
            .chain((1..self.re.captures_len()).map(|i| format!("${i}")))
            .chain(["$&".to_owned(), "$$".to_owned()])
            .collect()
    }

    pub(super) fn matches(&self, value: Value, work: &mut usize) -> Result<Value> {
        if value.is_null() {
            return Ok(false.into());
        }
        let text = value.as_str().ok_or("Для matches нужна строка")?;
        charge(work, text.len())?;
        Ok(Value::Bool(match &self.re {
            Engine::Plain(re) => re.is_match(text),
            Engine::Context(re) => re.captures_at(text, 0).is_some(),
        }))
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
            let Some((caps, base)) = self.re.captures_at(text, at) else {
                break;
            };
            let m = caps.get(base).expect("whole match");
            if let Some(template) = replacement {
                out.push(&text[last..m.start()])?;
                charge(work, template.len())?;
                out.expand(template, &caps, base, text, self.named)?;
                last = m.end();
                if !self.global {
                    break;
                }
            } else if m.is_empty() && text.is_empty() {
                return Ok(Value::Array(vec![]));
            } else if !m.is_empty() || (m.start() != last && m.end() != text.len()) {
                out.part(Some(&text[last..m.start()]))?;
                for capture in caps.iter().skip(base + 1) {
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
    fn expand(
        &mut self,
        mut rest: &str,
        caps: &Captures<'_>,
        base: usize,
        text: &str,
        mut named: bool,
    ) -> Result<()> {
        let whole = caps.get(base).expect("whole match");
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
                b'<' if named => {
                    let Some((name, _)) = after[1..].split_once('>') else {
                        // Without a closing delimiter, later $< tokens cannot
                        // be complete either. Avoid rescanning the same suffix.
                        named = false;
                        self.push("$")?;
                        continue;
                    };
                    used = name.len() + 2;
                    caps.name(name).map_or("", |v| v.as_str())
                }
                b'0'..=b'9' => {
                    let mut n = (next - b'0') as usize;
                    if let Some(&second) = after.as_bytes().get(1).filter(|c| c.is_ascii_digit()) {
                        let pair = n * 10 + (second - b'0') as usize;
                        if pair > 0 && pair < caps.len() - base {
                            n = pair;
                            used = 2;
                        }
                    }
                    if n == 0 || n >= caps.len() - base {
                        self.push("$")?;
                        continue;
                    }
                    caps.get(base + n).map_or("", |v| v.as_str())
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn named_replacements_respect_groups_context_and_output_budget() {
        let mut work = 100_000;
        for (regex, source, replacement, expected) in [
            (
                r"/(?<day>\d+)\.(?<month>\d+)/g",
                "25.12 01.02",
                "$<month>/$<day>",
                "12/25 02/01",
            ),
            (
                r"/(?<=№)(?<ckobsHit>\d+)(?=шт)/g",
                "№12шт",
                "[$<ckobsHit>:$1:$&]",
                "№[12:12:12]шт",
            ),
            (
                r"/(?<!x)(?<n>a)(?<extra>b)?/g",
                "a xa ab",
                "$<extra>$<n>$<missing>",
                "a xa ba",
            ),
            (
                r"/(?<n>a)/",
                "a",
                "$$<n> $<broken $1 $<",
                "$<n> $<broken a $<",
            ),
            (r"/(a)(?=b)/", "ab", "$<n>:$1", "$<n>:ab"),
        ] {
            let pattern = Pattern::compile(regex).unwrap();
            let replace = |budget, work: &mut usize| {
                pattern.apply(
                    "replace",
                    json!(source),
                    Some(json!(replacement)),
                    budget,
                    work,
                )
            };
            assert_eq!(replace(expected.len(), &mut work).unwrap(), json!(expected));
            assert!(replace(expected.len() - 1, &mut work).is_err());
        }
    }

    #[test]
    fn formula_context_excludes_assertions_from_captures() {
        let mut work = 100_000;
        let re = Pattern::compile(r"/(?<=№)(\d+)(?=шт)/gi").unwrap();
        let text = json!("№12шт №4ШТ 3шт №7");
        assert_eq!(re.matches(text.clone(), &mut work).unwrap(), json!(true));
        assert_eq!(
            re.apply(
                "replace",
                text.clone(),
                Some(json!("[$1:$&]")),
                1024,
                &mut work
            )
            .unwrap(),
            json!("№[12:12]шт №[4:4]ШТ 3шт №7")
        );
        assert_eq!(
            re.apply("split", text, None, 1024, &mut work).unwrap(),
            json!(["№", "12", "шт №", "4", "ШТ 3шт №7"])
        );
        let next = Pattern::compile("/a(?=a)/g").unwrap();
        assert_eq!(
            next.apply("replace", json!("aaa"), Some(json!("b")), 1024, &mut work)
                .unwrap(),
            json!("bba")
        );
    }

    #[test]
    fn formula_context_bounds_and_flags() {
        let mut work = 100_000;
        let mixed = Pattern::compile("/(?<=x|abc)(a)(?!z|xx)/g").unwrap();
        assert_eq!(
            mixed
                .apply(
                    "replace",
                    json!("xa abca xaz abcaxx"),
                    Some(json!("$1!")),
                    1024,
                    &mut work
                )
                .unwrap(),
            json!("xa! abca! xaz abcaxx")
        );
        let negative = Pattern::compile("/(?<!x)(a)(?!z)/g").unwrap();
        assert_eq!(
            negative
                .apply(
                    "replace",
                    json!("aa xa az a"),
                    Some(json!("$1!")),
                    1024,
                    &mut work
                )
                .unwrap(),
            json!("a!a! xa az a!")
        );
        for (regex, expected) in [
            (r"/^abc(?=d)/", false),
            (r"/^abc(?=d)/m", true),
            (r"/(?<!.)abc/", true),
            (r"/(?<!.)abc/s", false),
        ] {
            assert_eq!(
                Pattern::compile(regex)
                    .unwrap()
                    .matches(json!("x\nabcd"), &mut work)
                    .unwrap(),
                json!(expected)
            );
        }
        for regex in [
            "/(?<=x+)a/",
            "/a(?=b*)/",
            "/(?<=x)a*/",
            "/a(?=(b))/",
            "/a(?=b)c/",
        ] {
            assert!(Pattern::compile(regex).is_err(), "{regex}");
        }
    }
}
