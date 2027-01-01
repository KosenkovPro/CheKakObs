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
    "В проверке контекста укажите непустые варианты символов или классов с ограниченной длиной";
const BODY: &str = "Между проверками контекста укажите непустое совпадение";

pub(super) enum Pattern {
    Plain(Regex),
    Context(Box<Context>),
}

#[derive(Debug)]
pub(crate) struct Context {
    original: String,
    body: std::ops::Range<usize>,
    full: Regex,
    body_index: usize,
    // At the beginning of a document fewer than width characters suffice
    // for a negative lookbehind. Do not slice the haystack: ^ and \b must
    // still see their original context.
    short: Option<Regex>,
    // Before a full-width prefix is available, shorter alternatives can
    // already decide the assertion. This regex only sees the prefix.
    early: Option<(Regex, bool)>,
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

pub(crate) fn formula_regex(source: &str, flags: &str) -> Result<Regex, regex::Error> {
    RegexBuilder::new(source)
        .size_limit(512 * 1024)
        .dfa_size_limit(256 * 1024)
        .nest_limit(48)
        .case_insensitive(flags.contains('i'))
        .multi_line(flags.contains('m'))
        .dot_matches_new_line(flags.contains('s'))
        .build()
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

    /// Only the consuming body is required for every context match, even
    /// at the start of a note where a negative lookbehind can be shorter.
    pub(super) fn body_hir(&self, case: bool) -> Option<Hir> {
        let body = match self {
            Self::Plain(re) => re.as_str(),
            Self::Context(re) => &re.original[re.body.clone()],
        };
        hir(body, case).ok()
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
        Self::parse_inner(pattern, case, None)
    }

    pub(crate) fn formula(pattern: &str, flags: &str) -> Result<Self, &'static str> {
        Self::parse_inner(pattern, !flags.contains('i'), Some(flags))
    }

    pub(crate) fn capture_names(&self) -> regex::CaptureNames<'_> {
        self.full.capture_names()
    }

    pub(crate) fn capture_count(&self) -> usize {
        self.full.captures_len() - 1
    }

    fn parse_inner(
        pattern: &str,
        case: bool,
        formula_flags: Option<&str>,
    ) -> Result<Self, &'static str> {
        // Formulas export the body's captures to replace and split. Capturing
        // inside assertions would change numbering between the two prefixes.
        let assertion = |source: &str| -> Result<Hir, &'static str> {
            let tree = if formula_flags.is_some_and(|flags| flags.contains('s')) {
                hir(&format!("(?s:{source})"), case)?
            } else {
                hir(source, case)?
            };
            if formula_flags.is_some() && tree.properties().explicit_captures_len() != 0 {
                return Err("В проверке контекста используйте группы без захвата (?:...)");
            }
            Ok(tree)
        };
        let build = |source: &str| {
            let Some(flags) = formula_flags else {
                return compile(source, case);
            };
            formula_regex(source, flags).map_err(|_| INVALID)
        };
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
        let mut early = None;
        let mut width = 0;
        let mut body_index = 1;
        let mut prefix = String::new();
        let mut suffix = String::new();
        if let Some(Ast::Group(group)) = parts.asts.first()
            && (pattern.starts_with("(?<=") || pattern.starts_with("(?<!"))
        {
            negative = pattern.starts_with("(?<!");
            start = group.span.end.offset;
            let mut exclusions = vec![&pattern[4..start - 1]];
            if negative {
                for node in parts.asts.iter().skip(1) {
                    let Ast::Group(group) = node else { break };
                    let at = group.span.start.offset;
                    if at != start || !pattern[at..].starts_with("(?<!") {
                        break;
                    }
                    start = group.span.end.offset;
                    exclusions.push(&pattern[at + 4..start - 1]);
                }
            }
            let source = join_exclusions(&exclusions)?;
            let tree = assertion(&source)?;
            let mut branches = alternatives(&tree)?;
            width = branches.iter().map(Vec::len).max().ok_or(FIXED)?;
            if branches.iter().any(|branch| branch.len() != width) {
                // All full matches must start exactly width scalars before
                // the body, even when a shorter branch would match first.
                early = Some((build(&format!(r"(?:{source})\z"))?, negative));
                let mut any = ClassUnicode::new([]);
                any.negate();
                let any = std::rc::Rc::new(any);
                for branch in &mut branches {
                    let pad = width - branch.len();
                    branch.splice(..0, std::iter::repeat_n(any.clone(), pad));
                }
            }
            prefix = if negative {
                complement(&branches, true)?
            } else if early.is_some() {
                positive_prefix(&branches)?
            } else {
                // Only search (not formulas) permits captures in the prefix.
                // A complemented prefix is generated without captures.
                body_index += tree.properties().explicit_captures_len() as usize;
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
                    let mut exclusions = vec![source];
                    for node in parts.asts.iter().rev().skip(1) {
                        let Ast::Group(group) = node else { break };
                        let at = group.span.start.offset;
                        if group.span.end.offset != end || !pattern[at..].starts_with("(?!") {
                            break;
                        }
                        exclusions.push(&pattern[at + 3..end - 1]);
                        end = at;
                    }
                    let excluded = join_exclusions(&exclusions)?;
                    complement(&alternatives(&assertion(&excluded)?)?, false)?
                } else {
                    if assertion(source)?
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
        // An unnamed wrapper leaves every name available to the user's pattern.
        let rest = format!("({body}){suffix}");
        let full = build(&format!("{prefix}{rest}"))?;
        let short = (negative || early.is_some())
            .then(|| build(&rest))
            .transpose()?;
        Ok(Self {
            original: pattern.to_owned(),
            body: start..end,
            full,
            body_index,
            short,
            early,
            width,
        })
    }

    fn next<'a>(&self, text: &'a str, from: usize) -> Option<Match<'a>> {
        self.captures_at(text, from)?.get(self.body_index)
    }

    pub(crate) fn captures_at<'a>(
        &self,
        text: &'a str,
        from: usize,
    ) -> Option<regex::Captures<'a>> {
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
                    let mut cursor = from;
                    let boundary = text
                        .char_indices()
                        .nth(self.width)
                        .map_or(text.len(), |(i, _)| i);
                    while cursor < boundary {
                        let caps = short.captures_at(text, cursor)?;
                        let hit = caps.get(self.body_index)?;
                        if hit.start() >= boundary {
                            break;
                        }
                        if self.early.as_ref().is_none_or(|(prefix, negative)| {
                            prefix.is_match(&text[..hit.start()]) != *negative
                        }) {
                            return Some(caps);
                        }
                        // A rejected start can overlap the next valid hit.
                        cursor = hit.start() + text[hit.start()..].chars().next()?.len_utf8();
                    }
                }
                begin = 0;
                break;
            }
        }
        self.full.captures_at(text, begin)
    }
}

// Adjacent negative assertions all inspect the same boundary. Keep inline
// flags local to their original group when combining the forbidden branches.
fn join_exclusions(sources: &[&str]) -> Result<String, &'static str> {
    if sources.len() > MAX_BRANCHES {
        return Err(LIMIT);
    }
    if let [only] = sources {
        return Ok((*only).to_owned());
    }
    Ok(format!("(?:{})", sources.join(")|(?:")))
}

// A small finite language of Unicode classes. Sharing the classes prevents a
// repeated Unicode property from copying thousands of ranges per alternative.
type Branch = Vec<std::rc::Rc<ClassUnicode>>;
const MAX_BRANCHES: usize = 32;
const MAX_WIDTH: usize = 32;

fn alternatives(tree: &Hir) -> Result<Vec<Branch>, &'static str> {
    use std::rc::Rc;
    fn product(left: &[Branch], right: &[Branch]) -> Result<Vec<Branch>, &'static str> {
        if left.len() * right.len() > MAX_BRANCHES {
            return Err(LIMIT);
        }
        let mut result = Vec::new();
        for a in left {
            for b in right {
                if a.len() + b.len() > MAX_WIDTH {
                    return Err(LIMIT);
                }
                result.push(a.iter().chain(b).cloned().collect());
            }
        }
        Ok(result)
    }
    fn expand(node: &Hir) -> Result<Vec<Branch>, &'static str> {
        match node.kind() {
            HirKind::Literal(lit) => {
                let mut row = Vec::new();
                for c in std::str::from_utf8(&lit.0).map_err(|_| FIXED)?.chars() {
                    if row.len() == MAX_WIDTH {
                        return Err(LIMIT);
                    }
                    row.push(Rc::new(ClassUnicode::new([ClassUnicodeRange::new(c, c)])));
                }
                Ok(vec![row])
            }
            HirKind::Class(Class::Unicode(class)) => Ok(vec![vec![Rc::new(class.clone())]]),
            HirKind::Capture(capture) => expand(&capture.sub),
            HirKind::Concat(parts) => {
                let mut rows = vec![vec![]];
                for part in parts {
                    rows = product(&rows, &expand(part)?)?;
                }
                Ok(rows)
            }
            HirKind::Alternation(parts) => {
                let mut rows = Vec::new();
                for part in parts {
                    rows.extend(expand(part)?);
                    if rows.len() > MAX_BRANCHES {
                        return Err(LIMIT);
                    }
                }
                Ok(rows)
            }
            HirKind::Repetition(rep) => {
                let max = rep.max.ok_or(FIXED)?;
                if max > MAX_WIDTH as u32 {
                    return Err(LIMIT);
                }
                let unit = expand(&rep.sub)?;
                let mut rows = Vec::new();
                let mut current = vec![vec![]];
                for n in 0..=max {
                    if n > 0 {
                        current = product(&current, &unit)?;
                    }
                    if n >= rep.min {
                        rows.extend(current.iter().cloned());
                        if rows.len() > MAX_BRANCHES {
                            return Err(LIMIT);
                        }
                    }
                }
                Ok(rows)
            }
            HirKind::Empty => Ok(vec![vec![]]),
            _ => Err(FIXED),
        }
    }
    let rows = expand(tree)?;
    if rows.is_empty() || rows.iter().any(Vec::is_empty) {
        return Err(FIXED);
    }
    Ok(rows)
}

fn positive_prefix(branches: &[Branch]) -> Result<String, &'static str> {
    let mut out = String::from("(?-i:");
    for (i, branch) in branches.iter().enumerate() {
        if i > 0 {
            out.push('|');
        }
        for class in branch {
            out.push_str(&Hir::class(Class::Unicode((**class).clone())).to_string());
            if out.len() > 96 * 1024 {
                return Err(LIMIT);
            }
        }
    }
    out.push(')');
    Ok(out)
}

// A negative assertion succeeds only if *all* alternatives fail. Partition
// the next character by the set of branches it can still satisfy. In particular
// [ab]c|ad must keep both suffixes alive after 'a'. A completed branch rejects
// that partition even when longer alternatives are still possible.
fn complement(branches: &[Branch], before: bool) -> Result<String, &'static str> {
    fn emit(
        rows: &[&Branch],
        at: usize,
        before: bool,
        out: &mut String,
        budget: &mut usize,
    ) -> Result<(), &'static str> {
        let mut all = ClassUnicode::new([]);
        all.negate();
        let mut parts = vec![(all, Vec::new())];
        for &row in rows {
            let mut split = Vec::new();
            for (mut rest, matched) in parts {
                let cost = 1 + rest.ranges().len() + row[at].ranges().len();
                *budget = budget.checked_sub(cost).ok_or(LIMIT)?;
                let mut both = rest.clone();
                both.intersect(&row[at]);
                if !both.ranges().is_empty() {
                    rest.difference(&row[at]);
                    if row.len() > at + 1 {
                        let mut next = matched.clone();
                        next.push(row);
                        split.push((both, next));
                    }
                }
                if !rest.ranges().is_empty() {
                    split.push((rest, matched));
                }
                if split.len() > 128 {
                    return Err(LIMIT);
                }
            }
            parts = split;
        }
        out.push_str("(?:");
        if !before {
            out.push_str(r"\z");
        }
        if before && parts.is_empty() {
            out.push_str("[a&&b]");
        }
        for (i, (class, next)) in parts.into_iter().enumerate() {
            if !before || i != 0 {
                out.push('|');
            }
            out.push_str(&Hir::class(Class::Unicode(class)).to_string());
            if out.len() > 96 * 1024 {
                return Err(LIMIT);
            }
            if !next.is_empty() {
                emit(&next, at + 1, before, out, budget)?;
            } else if before && at + 1 < rows[0].len() {
                out.push_str(&format!("(?s:.{{{}}})", rows[0].len() - at - 1));
            }
        }
        out.push(')');
        Ok(())
    }
    let mut out = String::from("(?-i:");
    emit(
        &branches.iter().collect::<Vec<_>>(),
        0,
        before,
        &mut out,
        &mut 256_000,
    )?;
    out.push(')');
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_context_branches_and_short_unicode_prefixes() {
        let cases: &[(&str, &str, &[&str])] = &[
            (
                "(?<!ab)(?<!c)X(?!ab)(?!z)",
                "X abX cX Xab Xz dX",
                &["X", "X"],
            ),
            ("X(?![ab]c|ad)", "Xac Xad Xbc Xbd Xa X", &["X", "X", "X"]),
            ("X(?!a|abc|b{1,3}c)", "Xa Xabc Xbc Xbbc Xbbb X", &["X", "X"]),
            ("(?<=а|🧭бб)х", "ах 🧭ббх вах вх", &["х", "х", "х"]),
            ("(?<!а|🧭бб)х", "хах 🧭ббх вах вх", &["х", "х"]),
            ("(?<=a|aaaa)aa", "aaa", &["aa"]),
            ("(?<!ab|cd)X(?!yz|🧭)", "XabXcdXefXyzX🧭X", &["X", "X"]),
            ("(?<=ab|cd)X", "abXcdXadX", &["X", "X"]),
        ];
        for &(source, text, expected) in cases {
            let pattern = Pattern::new(source, true).unwrap();
            let hits = pattern
                .find_iter(text)
                .map(|m| m.as_str())
                .collect::<Vec<_>>();
            assert_eq!(hits.as_slice(), expected, "{source}");
        }
        let folded = Pattern::new("(?<!АРХИВ/|TMP/)отчёт", false).unwrap();
        assert!(!folded.is_match("tmp/ОТЧЁТ"));
        assert!(!folded.is_match("папка/архив/отчёт"));
        assert!(folded.is_match("дом/Отчёт"));
        for source in ["X(?!a*)", "X(?!(?:ab|cd){6})", "(?<=a{33}|ab)X"] {
            assert!(Pattern::new(source, true).is_err(), "{source}");
        }
    }

    #[test]
    fn user_capture_names_do_not_change_context_match_range() {
        for (source, text) in [
            ("(?<=(a)(b))(?<ckobsHit>cd)(?=e)", "abcde"),
            ("(?<!(a)(b))(?<ckobsHit>cd)(?=e)", "xxcde"),
            ("(?<!(a)(b))(?<ckobsHit>cd)(?=e)", "cde"),
        ] {
            let pattern = Pattern::new(source, true).unwrap();
            let found: Vec<_> = pattern.find_iter(text).map(|m| m.as_str()).collect();
            assert_eq!(found, ["cd"]);
        }
    }
}
