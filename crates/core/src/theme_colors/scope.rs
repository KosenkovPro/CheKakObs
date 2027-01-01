//! Import a static desktop palette for each theme. Unknown media features
//! never enable a rule, even inside a negated query.
use super::{
    CALLOUT_LIMIT, Error, Import, Parser, Vars, callouts, declarations, editor_rules, raw,
    selectors,
};
use cssparser::Delimiter;

const BOTH: u8 = 3;
const LIGHT: u8 = 1;
const DARK: u8 = 2;

// Only classes with a known desktop meaning may participate in a
// functional selector. An unknown negated class must never enable a rule.
fn class(name: &str) -> Option<u8> {
    Some(match name {
        "theme-light" => LIGHT,
        "theme-dark" => DARK,
        "is-desktop" => BOTH,
        "is-mobile" => 0,
        "is-win" | "is-mac" | "is-linux" if !super::PLATFORM_CLASS.is_empty() => {
            if name == super::PLATFORM_CLASS {
                BOTH
            } else {
                0
            }
        }
        _ => return None,
    })
}

// Parse the supported subset without splitting nested lists on their
// inner commas. The mask and specificity must be computed independently:
// even a nonmatching alternative participates in :is() / :not() rank.
const MAX_DEPTH: u8 = 8;

fn compound(rest: &mut &str, depth: u8) -> Option<(u8, u8)> {
    let mut mask = BOTH;
    let mut weight = 0u8;
    let mut consumed = false;
    loop {
        if let Some(tail) = rest.strip_prefix('.') {
            let end = tail
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                .unwrap_or(tail.len());
            mask &= class(&tail[..end])?;
            weight += 2;
            *rest = &tail[end..];
        } else if rest.starts_with(':') {
            if depth >= MAX_DEPTH {
                return None;
            }
            let (function, tail) = rest.split_once('(')?;
            if !matches!(function, ":is" | ":not" | ":where") {
                return None;
            }
            *rest = tail;
            let mut union = 0;
            let mut strongest = 0;
            loop {
                *rest = rest.trim_ascii_start();
                let (matched, score) = compound(rest, depth + 1)?;
                union |= matched;
                strongest = strongest.max(score);
                *rest = rest.trim_ascii_start();
                if let Some(tail) = rest.strip_prefix(')') {
                    *rest = tail;
                    break;
                }
                *rest = rest.strip_prefix(',')?;
            }
            mask &= if function == ":not" {
                BOTH ^ union
            } else {
                union
            };
            if function != ":where" {
                weight += strongest;
            }
        } else {
            break;
        }
        if weight > 15 {
            return None;
        }
        consumed = true;
    }
    consumed.then_some((mask, weight))
}

pub(super) fn root(selector: &str) -> [u8; 2] {
    if selector.is_empty() {
        return [0, 0];
    }
    // Reserve zero for no match, including when :where has zero specificity.
    let (rank, mut rest) = if let Some(tail) = selector.strip_prefix(":root") {
        (3u8, tail)
    } else if let Some(tail) = selector
        .strip_prefix("body")
        .or_else(|| selector.strip_prefix("html"))
    {
        (2, tail)
    } else {
        (1, selector)
    };
    if rest.is_empty() {
        return [rank; 2];
    }
    let Some((mask, weight)) = compound(&mut rest, 0) else {
        return [0, 0];
    };
    if !rest.is_empty() || rank + weight > 16 {
        return [0, 0];
    }
    filter([rank + weight; 2], mask)
}

fn descendant_rank(score: u8) -> u8 {
    match score.checked_sub(1) {
        Some(r) => 1 + (r / 2) * 4 + r % 2,
        None => 0,
    }
}

// Whitespace after a comma in :is(...) is not a descendant combinator.
pub(super) fn first_compound(selector: &str) -> (&str, &str) {
    let mut depth = 0usize;
    for (i, ch) in selector.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 && ch.is_ascii_whitespace() => return selector.split_at(i),
            _ => {}
        }
    }
    (selector, "")
}

// A declaration on body wins over inherited html values, even if the
// declaration on html is important. This bit never applies to editor or
// callout rules: their ancestors only contribute specificity.
pub(super) const BODY: u8 = 128;

fn prefix(selector: &str) -> ([u8; 2], &str, bool) {
    let (first, rest) = first_compound(selector);
    for (parent, weight) in [("html:root", 5), (":root", 4), ("html", 1)] {
        let Some(tail) = selector.strip_prefix(parent) else {
            continue;
        };
        if tail.is_empty() {
            return ([1 + weight; 2], "", false);
        }
        if !tail.starts_with('>') && !tail.starts_with(char::is_whitespace) {
            continue;
        }
        let tail = tail.trim_ascii_start();
        let direct = tail.starts_with('>');
        let tail = tail.strip_prefix('>').unwrap_or(tail).trim_ascii_start();
        let (body, remaining) = first_compound(tail);
        if !body.starts_with("html") && !body.starts_with(":root") {
            let mode = root(body);
            if mode != [0, 0] {
                return (
                    mode.map(|n| {
                        if n == 0 {
                            0
                        } else {
                            descendant_rank(n) + weight
                        }
                    }),
                    remaining,
                    true,
                );
            }
        }
        if !direct {
            return ([1 + weight; 2], tail, false);
        }
        return ([0, 0], selector, false);
    }
    let mode = root(first).map(descendant_rank);
    let inherited = first.starts_with("html") || first.starts_with(":root");
    (mode, rest, !inherited)
}

pub(super) fn palette(selector: &str) -> [u8; 2] {
    let (mode, rest, body) = prefix(selector);
    if !rest.trim().is_empty() {
        return [0, 0];
    }
    mode.map(|score| {
        if body && score != 0 {
            score | BODY
        } else {
            score
        }
    })
}

pub(super) fn editor_prefix(selector: &str) -> ([u8; 2], &str) {
    let (mode, rest, _) = prefix(selector);
    if mode == [0, 0] {
        ([1, 1], selector)
    } else {
        (mode, rest)
    }
}

fn filter(mut scores: [u8; 2], mask: u8) -> [u8; 2] {
    if mask & LIGHT == 0 {
        scores[0] = 0;
    }
    if mask & DARK == 0 {
        scores[1] = 0;
    }
    scores
}

#[derive(Clone, Copy)]
enum Query {
    Media,
    Supports,
}

// Evaluate static color probes with the same decoder as imported colors.
// A property outside this subset is unknown, not a negative capability.
fn supports_color(p: &mut Parser<'_>, property: &str) -> Result<u8, Error> {
    if !matches!(
        property.to_ascii_lowercase().as_str(),
        "color"
            | "background-color"
            | "border-color"
            | "outline-color"
            | "text-decoration-color"
            | "caret-color"
            | "accent-color"
            | "fill"
            | "stroke"
    ) {
        return Err(p.new_error_for_next_token());
    }
    let value = raw(p)?;
    if value.is_empty()
        || value.len() > 4096
        || value.contains([';', '!', '{', '}', '\\', '"', '\''])
    {
        return Err(p.new_error_for_next_token());
    }
    let lower = value.to_ascii_lowercase();
    if lower.contains("var(")
        || lower.contains("env(")
        || lower.contains("url(")
        || lower.contains("/*")
    {
        return Err(p.new_error_for_next_token());
    }
    // A multi-value border shorthand is outside the static color subset.
    // Avoid activating a fallback under not for an unrecognized grammar.
    let mut probe = Parser::new(value);
    match probe.next()? {
        cssparser::Token::Function(_) => {
            probe.parse_nested_block(raw)?;
        }
        cssparser::Token::Ident(_) | cssparser::Token::Hash(_) | cssparser::Token::IDHash(_) => {}
        _ => return Err(p.new_error_for_next_token()),
    }
    probe.expect_exhausted()?;
    let mut mask = 0;
    for (dark, bit) in [(false, LIGHT), (true, DARK)] {
        if super::expressions::supported_color(value, dark) {
            mask |= bit;
        }
    }
    Ok(mask)
}

fn atom(p: &mut Parser<'_>, depth: u8, query: Query) -> Result<u8, Error> {
    if depth >= MAX_DEPTH {
        return Err(p.new_error_for_next_token());
    }
    p.expect_parenthesis_block()?;
    p.parse_nested_block(|f| {
        if let Ok(property) = f.try_parse(|p| -> Result<_, Error> {
            let name = p.expect_ident_cloned()?;
            p.expect_colon()?;
            Ok(name)
        }) {
            match query {
                Query::Supports => return supports_color(f, &property),
                Query::Media if property.eq_ignore_ascii_case("prefers-color-scheme") => {
                    return match f.expect_ident_cloned()?.to_ascii_lowercase().as_str() {
                        "light" => Ok(LIGHT),
                        "dark" => Ok(DARK),
                        _ => Err(f.new_error_for_next_token()),
                    };
                }
                Query::Media => return Err(f.new_error_for_next_token()),
            }
        }
        condition(f, depth + 1, true, query)
    })
}

// Do not short circuit: any unknown feature invalidates its whole query,
// including when it appears in the other branch of a negated expression.
fn condition(p: &mut Parser<'_>, depth: u8, allow_or: bool, query: Query) -> Result<u8, Error> {
    if p.try_parse(|p| p.expect_ident_matching("not")).is_ok() {
        let mask = atom(p, depth, query)?;
        p.expect_exhausted()?;
        return Ok(BOTH ^ mask);
    }
    let mut mask = atom(p, depth, query)?;
    let mut operator = None;
    while !p.is_exhausted() {
        let union = match p.expect_ident_cloned()?.to_ascii_lowercase().as_str() {
            "and" => false,
            "or" if allow_or => true,
            _ => return Err(p.new_error_for_next_token()),
        };
        if operator.is_some_and(|previous| previous != union) {
            return Err(p.new_error_for_next_token());
        }
        operator = Some(union);
        let right = atom(p, depth, query)?;
        mask = if union { mask | right } else { mask & right };
    }
    Ok(mask)
}

fn media_query(p: &mut Parser<'_>) -> Result<u8, Error> {
    let negate = p.try_parse(|p| p.expect_ident_matching("not")).is_ok();
    let only = !negate && p.try_parse(|p| p.expect_ident_matching("only")).is_ok();
    let mut mask = if let Ok(name) = p.try_parse(|p| p.expect_ident_cloned()) {
        match name.to_ascii_lowercase().as_str() {
            "screen" | "all" => BOTH,
            "print" => 0,
            _ => return Err(p.new_error_for_next_token()),
        }
    } else if only {
        return Err(p.new_error_for_next_token());
    } else if negate {
        let mask = atom(p, 0, Query::Media)?;
        p.expect_exhausted()?;
        return Ok(BOTH ^ mask);
    } else {
        return condition(p, 0, true, Query::Media);
    };
    if !p.is_exhausted() {
        p.expect_ident_matching("and")?;
        mask &= condition(p, 0, false, Query::Media)?;
    }
    Ok(if negate { BOTH ^ mask } else { mask })
}

fn conditional_mask(selector: &str) -> u8 {
    let (query, rest) = if selector
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("@media"))
    {
        (Query::Media, &selector[6..])
    } else if selector
        .get(..9)
        .is_some_and(|s| s.eq_ignore_ascii_case("@supports"))
    {
        (Query::Supports, &selector[9..])
    } else {
        return 0;
    };
    if !rest.starts_with(char::is_whitespace) && !rest.starts_with('(') && !rest.starts_with("/*") {
        return 0;
    }
    if matches!(query, Query::Supports) {
        return condition(&mut Parser::new(rest), 0, true, query).unwrap_or(0);
    }
    Parser::new(rest)
        .parse_comma_separated_ignoring_errors(media_query)
        .into_iter()
        .fold(0, |mask, next| mask | next)
}

pub(super) fn collect(
    source: &str,
    vars: &mut [Vars; 2],
    result: &mut Import,
) -> Result<(), &'static str> {
    visit(source, vars, result, BOTH, 0)
}

fn visit(
    source: &str,
    vars: &mut [Vars; 2],
    result: &mut Import,
    mask: u8,
    depth: u8,
) -> Result<(), &'static str> {
    let mut p = Parser::new(source);
    while !p.is_exhausted() {
        let selector = p
            .parse_until_before(Delimiter::CurlyBracketBlock | Delimiter::Semicolon, raw)
            .map_err(|_| "Invalid selector")?;
        if p.try_parse(|p| p.expect_semicolon()).is_ok() {
            result.skipped_rules += 1;
            continue;
        }
        p.expect_curly_bracket_block()
            .map_err(|_| "Expected CSS block")?;
        if selector.starts_with('@') {
            let nested = mask & conditional_mask(selector);
            let block = p
                .parse_nested_block(raw)
                .map_err(|_| "Invalid conditional rule")?;
            if nested == 0 || depth >= MAX_DEPTH {
                result.skipped_rules += 1;
            } else {
                visit(block, vars, result, nested, depth + 1)?;
            }
            continue;
        }
        // Commas inside functional selectors and attribute strings are data.
        // Never promote a nested match to an independent global rule.
        let list = Parser::new(selector).parse_comma_separated_ignoring_errors(raw);
        let scores = filter(selectors(&list), mask);
        let mut rules = editor_rules(&list);
        let mut panels = callouts::rules(&list);
        if panels.len() > CALLOUT_LIMIT {
            return Err("Too many callout selectors");
        }
        rules.retain_mut(|(_, s)| {
            *s = filter(*s, mask);
            *s != [0, 0]
        });
        panels.retain_mut(|(_, s)| {
            *s = filter(*s, mask);
            *s != [0, 0]
        });
        if scores == [0, 0] && rules.is_empty() && panels.is_empty() {
            p.parse_nested_block(raw).map_err(|_| "Invalid rule")?;
            result.skipped_rules += 1;
            continue;
        }
        p.parse_nested_block(|p| declarations(p, scores, &rules, &panels, vars))
            .map_err(|_| "Invalid declarations")?;
    }
    Ok(())
}
