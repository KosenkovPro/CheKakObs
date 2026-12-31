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
        "is-win" if cfg!(windows) => BOTH,
        "is-mac" | "is-linux" if cfg!(windows) => 0,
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

pub(super) fn descendant_rank(score: u8) -> u8 {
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

fn filter(mut scores: [u8; 2], mask: u8) -> [u8; 2] {
    if mask & LIGHT == 0 {
        scores[0] = 0;
    }
    if mask & DARK == 0 {
        scores[1] = 0;
    }
    scores
}

fn media_atom(p: &mut Parser<'_>, depth: u8) -> Result<u8, Error> {
    if depth >= MAX_DEPTH {
        return Err(p.new_error_for_next_token());
    }
    p.expect_parenthesis_block()?;
    p.parse_nested_block(|f| {
        if f.try_parse(|p| p.expect_ident_matching("prefers-color-scheme"))
            .is_ok()
        {
            f.expect_colon()?;
            return match f.expect_ident_cloned()?.to_ascii_lowercase().as_str() {
                "light" => Ok(LIGHT),
                "dark" => Ok(DARK),
                _ => Err(f.new_error_for_next_token()),
            };
        }
        media_condition(f, depth + 1, true)
    })
}

// Do not short circuit: any unknown feature invalidates its whole query,
// including when it appears in the other branch of a negated expression.
fn media_condition(p: &mut Parser<'_>, depth: u8, allow_or: bool) -> Result<u8, Error> {
    if p.try_parse(|p| p.expect_ident_matching("not")).is_ok() {
        let mask = media_atom(p, depth)?;
        p.expect_exhausted()?;
        return Ok(BOTH ^ mask);
    }
    let mut mask = media_atom(p, depth)?;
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
        let right = media_atom(p, depth)?;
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
        let mask = media_atom(p, 0)?;
        p.expect_exhausted()?;
        return Ok(BOTH ^ mask);
    } else {
        return media_condition(p, 0, true);
    };
    if !p.is_exhausted() {
        p.expect_ident_matching("and")?;
        mask &= media_condition(p, 0, false)?;
    }
    Ok(if negate { BOTH ^ mask } else { mask })
}

fn media(selector: &str) -> u8 {
    let Some(prefix) = selector.get(..6) else {
        return 0;
    };
    if !prefix.eq_ignore_ascii_case("@media") {
        return 0;
    }
    let rest = &selector[6..];
    if !rest.starts_with(char::is_whitespace) && !rest.starts_with('(') && !rest.starts_with("/*") {
        return 0;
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
            let nested = mask & media(selector);
            let block = p
                .parse_nested_block(raw)
                .map_err(|_| "Invalid media rule")?;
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
