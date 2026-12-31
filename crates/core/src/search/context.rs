//! Edge assertions in vault search. Compile to bounded regular context plus a
//! capture of the actual match. No recursive backtracking engine or scripts.
use regex::{Match, Regex, RegexBuilder};
use regex_syntax::{
    ast::{Ast, parse::ParserBuilder as AstBuilder},
    hir::{Class, ClassUnicode, ClassUnicodeRange, Hir, HirKind},
};

const INVALID: &str = "Проверьте регулярное выражение или его размер";
const POSITION: &str = "Проверка назад допустима в начале, проверка вперёд — в конце выражения";
const LIMIT: &str = "Слишком сложная проверка контекста в регулярном выражении";
const FIXED: &str =
    "Для проверки контекста укажите последовательность символов или классов фиксированной длины";
const BODY: &str = "Между проверками контекста укажите непустое совпадение";

pub(super) enum Pattern {
    Plain(Regex),
    Context(Box<Context>),
}

pub(crate) struct Context {
    original: String,
    full: Regex,
    // At the beginning of a document fewer than width characters suffice
    // for a negative lookbehind. Do not slice the haystack: ^ and \b must
    // still see their original context.
    short: Option<Regex>,
    width: usize,
}

fn compile(pattern: &str, case: bool) -> Result<Regex, &'static str> {
    RegexBuilder::new(pattern)
        .case_insensitive(!case)
        .multi_line(true)
        .size_limit(2 << 20)
        .dfa_size_limit(1 << 20)
        .nest_limit(48)
        .build()
        .map_err(|_| INVALID)
}

impl Pattern {
    pub(super) fn new(pattern: &str, case: bool) -> Result<Self, &'static str> {
        if let Ok(re) = compile(pattern, case) {
            return Ok(Self::Plain(re));
        }
        if !["(?<=", "(?<!", "(?=", "(?!"]
            .iter()
            .any(|s| pattern.contains(s))
        {
            return Err(INVALID);
        }
        Context::parse(pattern, case).map(|p| Self::Context(Box::new(p)))
    }

    pub(super) fn as_str(&self) -> &str {
        match self {
            Self::Plain(re) => re.as_str(),
            Self::Context(re) => &re.original,
        }
    }

    pub(super) fn is_match(&self, text: &str) -> bool {
        match self {
            Self::Plain(re) => re.is_match(text),
            Self::Context(re) => re.next(text, 0).is_some(),
        }
    }

    pub(super) fn find_iter<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Match<'a>> + 'a {
        let mut plain = match self {
            Self::Plain(re) => Some(re.find_iter(text)),
            _ => None,
        };
        let mut from = 0;
        std::iter::from_fn(move || {
            if let Some(matches) = &mut plain {
                return matches.next();
            }
            let Self::Context(re) = self else { return None };
            let hit = re
                .next(text, from)
                .filter(|m| m.start() >= from && !m.is_empty())?;
            // Resume at the end of the body, even if a lookahead consumed
            // characters that belong to the next non-overlapping hit.
            from = hit.end();
            Some(hit)
        })
    }
}

fn hir(pattern: &str, case: bool) -> Result<Hir, &'static str> {
    regex_syntax::ParserBuilder::new()
        .nest_limit(48)
        .multi_line(true)
        .case_insensitive(!case)
        .build()
        .parse(pattern)
        .map_err(|_| INVALID)
}

impl Context {
    pub(crate) fn path_rule(pattern: &str) -> Result<Option<Self>, &'static str> {
        // Leave valid Rust expressions (including literal syntax in classes)
        // in the size-limited RegexSet.
        if pattern.contains("(?")
            && let Err(error) = AstBuilder::new().build().parse(pattern)
            && matches!(
                error.kind(),
                regex_syntax::ast::ErrorKind::UnsupportedLookAround
            )
        {
            return Self::parse(pattern, true).map(Some);
        }
        Ok(None)
    }

    pub(crate) fn source(&self) -> &str {
        &self.original
    }

    pub(crate) fn matches_path(&self, path: &str) -> bool {
        self.next(path, 0).is_some()
    }

    fn parse(pattern: &str, case: bool) -> Result<Self, &'static str> {
        // Equal-length placeholders let the AST locate balanced, top-level
        // groups in the original UTF-8 string, including escaped parentheses.
        let shape = pattern
            .replace("(?<=", "(?i:")
            .replace("(?<!", "(?i:")
            .replace("(?=", "(?:")
            .replace("(?!", "(?:");
        let ast = AstBuilder::new()
            .nest_limit(48)
            .build()
            .parse(&shape)
            .map_err(|_| INVALID)?;
        let Ast::Concat(parts) = &ast else {
            return Err(POSITION);
        };
        // Wrapping a body in a capture must not change the scope of flags.
        if parts.asts.iter().any(|node| matches!(node, Ast::Flags(_))) {
            return Err(INVALID);
        }
        let mut start = 0;
        let mut end = pattern.len();
        let mut negative = false;
        let mut width = 0;
        let mut prefix = String::new();
        let mut suffix = String::new();
        if let Some(Ast::Group(group)) = parts.asts.first()
            && (pattern.starts_with("(?<=") || pattern.starts_with("(?<!"))
        {
            negative = pattern.starts_with("(?<!");
            start = group.span.end.offset;
            let source = &pattern[4..start - 1];
            let classes = sequence(source, case)?;
            width = classes.len();
            prefix = if negative {
                complement(classes, true)?
            } else {
                format!("(?:{source})")
            };
        }
        if let Some(Ast::Group(group)) = parts.asts.last()
            && group.span.end.offset == pattern.len()
        {
            let at = group.span.start.offset;
            let tail = &pattern[at..];
            if tail.starts_with("(?=") || tail.starts_with("(?!") {
                end = at;
                let source = &tail[3..tail.len() - 1];
                suffix = if tail.starts_with("(?!") {
                    complement(sequence(source, case)?, false)?
                } else {
                    if hir(source, case)?
                        .properties()
                        .maximum_len()
                        .is_none_or(|n| n > 512)
                    {
                        return Err(LIMIT);
                    }
                    format!("(?:{source})")
                };
            }
        }
        if start >= end {
            return Err(BODY);
        }
        if start == 0 && end == pattern.len() {
            return Err(POSITION);
        }
        let body = &pattern[start..end];
        if hir(body, case)?.properties().minimum_len().unwrap_or(0) == 0 {
            return Err(BODY);
        }
        let rest = format!("(?P<ckobsHit>{body}){suffix}");
        let full = compile(&format!("{prefix}{rest}"), case)?;
        let short = negative.then(|| compile(&rest, case)).transpose()?;
        Ok(Self {
            original: pattern.to_owned(),
            full,
            short,
            width,
        })
    }

    fn next<'a>(&self, text: &'a str, from: usize) -> Option<Match<'a>> {
        if from >= text.len() {
            return None;
        }
        let mut chars = text[..from].char_indices().rev();
        let mut begin = from;
        for _ in 0..self.width {
            if let Some((at, _)) = chars.next() {
                begin = at;
            } else {
                if let Some(short) = &self.short {
                    let hit = short.captures_at(text, from)?.name("ckobsHit")?;
                    if text[..hit.start()].chars().take(self.width).count() < self.width {
                        return Some(hit);
                    }
                }
                begin = 0;
                break;
            }
        }
        self.full.captures_at(text, begin)?.name("ckobsHit")
    }
}

// Decode fixed-length context as Unicode scalars, never byte counts. Case
// folding is applied by the syntax parser before complementing a class.
fn sequence(source: &str, case: bool) -> Result<Vec<Class>, &'static str> {
    fn append(node: &Hir, out: &mut Vec<Class>) -> Result<(), &'static str> {
        match node.kind() {
            HirKind::Literal(lit) => {
                for c in std::str::from_utf8(&lit.0).map_err(|_| FIXED)?.chars() {
                    out.push(Class::Unicode(ClassUnicode::new([ClassUnicodeRange::new(
                        c, c,
                    )])));
                    if out.len() > 32 {
                        return Err(LIMIT);
                    }
                }
            }
            HirKind::Class(class @ Class::Unicode(_)) => out.push(class.clone()),
            HirKind::Capture(capture) => append(&capture.sub, out)?,
            HirKind::Concat(parts) => {
                for part in parts {
                    append(part, out)?;
                }
            }
            HirKind::Repetition(rep) if rep.max == Some(rep.min) && (1..=32).contains(&rep.min) => {
                for _ in 0..rep.min {
                    append(&rep.sub, out)?;
                }
            }
            _ => return Err(FIXED),
        }
        if out.len() > 32 {
            return Err(LIMIT);
        }
        Ok(())
    }
    let mut classes = Vec::new();
    append(&hir(source, case)?, &mut classes)?;
    if classes.is_empty() {
        return Err(FIXED);
    }
    Ok(classes)
}

// A sequence fails at its first differing character. A missing character at
// EOF also fails a lookahead. For lookbehind consume the rest of the prefix
// so every branch ends exactly where the captured body must begin.
fn complement(classes: Vec<Class>, before: bool) -> Result<String, &'static str> {
    let len = classes.len();
    let mut out = String::from("(?-i:");
    for (i, mut class) in classes.into_iter().enumerate() {
        let yes = Hir::class(class.clone());
        class.negate();
        let no = Hir::class(class);
        out.push_str("(?:");
        if !before {
            out.push_str(r"\z|");
        }
        out.push_str(&no.to_string());
        if i + 1 < len {
            if before {
                out.push_str(&format!("(?s:.{{{}}})", len - i - 1));
            }
            out.push('|');
            out.push_str(&yes.to_string());
        }
        if out.len() > 96 * 1024 {
            return Err(LIMIT);
        }
    }
    out.extend(std::iter::repeat_n(')', len + 1));
    Ok(out)
}
