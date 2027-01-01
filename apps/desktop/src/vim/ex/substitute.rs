//! Line-scoped substitution with bounded regex compilation and output.
//! Expand captures ourselves so dollar amounts in note text remain literal.
use super::{EMPTY, Error, INVALID, LARGE, LIMIT};
use regex::RegexBuilder;

fn field<'a>(input: &mut &'a str, sep: char, required: bool) -> Result<&'a str, Error> {
    let mut escaped = false;
    for (i, c) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if c == sep {
            let value = &input[..i];
            *input = &input[i + c.len_utf8()..];
            return Ok(value);
        }
    }
    if required || escaped {
        return Err(INVALID);
    }
    Ok(std::mem::take(input))
}

fn pattern(raw: &str, sep: char) -> Result<String, Error> {
    if raw.is_empty() {
        return Err(INVALID);
    }
    if let Some(literal) = raw.strip_prefix("\\V") {
        return Ok(regex::escape(
            &literal.replace(&format!("\\{sep}"), &sep.to_string()),
        ));
    }
    let extended = raw.starts_with("\\v");
    let mut chars = raw.strip_prefix("\\v").unwrap_or(raw).chars();
    let mut out = String::new();
    let mut class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next().ok_or(INVALID)? {
                ch if ch == sep => out.push_str(&regex::escape(&ch.to_string())),
                '<' | '>' => out.push_str("\\b"),
                ch @ ('(' | ')' | '+' | '?' | '|' | '{' | '}') if !extended && !class => {
                    out.push(ch)
                }
                ch => {
                    out.push('\\');
                    out.push(ch);
                }
            },
            '[' => {
                class = true;
                out.push(c);
            }
            ']' => {
                class = false;
                out.push(c);
            }
            '(' | ')' | '+' | '?' | '|' | '{' if !extended && !class => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    Ok(out)
}

enum Part {
    Text(String),
    Group(usize),
}
fn replacement(raw: &str, sep: char, groups: usize) -> Result<Vec<Part>, Error> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        let n = match c {
            '&' => 0,
            '\\' => match chars.next().ok_or(INVALID)? {
                c @ '0'..='9' => c as usize - '0' as usize,
                c if c == sep || matches!(c, '&' | '\\') => {
                    text.push(c);
                    continue;
                }
                'r' => {
                    text.push('\n');
                    continue;
                }
                't' => {
                    text.push('\t');
                    continue;
                }
                _ => return Err(INVALID),
            },
            _ => {
                text.push(c);
                continue;
            }
        };
        if n >= groups {
            return Err(INVALID);
        }
        if !text.is_empty() {
            parts.push(Part::Text(std::mem::take(&mut text)));
        }
        parts.push(Part::Group(n));
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    Ok(parts)
}

pub(super) fn apply(old: &str, mut cmd: &str) -> Result<(String, usize), Error> {
    let sep = cmd
        .chars()
        .next()
        .filter(|c| c.is_ascii_punctuation() && !matches!(*c, '\\' | '|' | '"'))
        .ok_or(INVALID)?;
    cmd = &cmd[1..];
    let search = pattern(field(&mut cmd, sep, true)?, sep)?;
    let replace = field(&mut cmd, sep, false)?;
    let flags = cmd.trim();
    if !flags.chars().all(|c| matches!(c, 'g' | 'i' | 'I')) {
        return Err(INVALID);
    }
    let re = RegexBuilder::new(&search)
        .size_limit(512 * 1024)
        .dfa_size_limit(1024 * 1024)
        .case_insensitive(flags.contains('i') && !flags.contains('I'))
        .build()
        .map_err(|_| "Недопустимый шаблон замены")?;
    let parts = replacement(replace, sep, re.captures_len())?;
    let mut output = String::new();
    let mut budget = 64 * 1024 * 1024usize;
    let mut count = 0usize;
    let mut pos = 0;
    for (i, line) in old.split('\n').enumerate() {
        if i > 0 {
            output.push('\n');
        }
        let line_start = output.len();
        let mut start = 0;
        for captures in re.captures_iter(line) {
            budget = budget.checked_sub(line.len() - start).ok_or(LARGE)?;
            let hit = captures.get(0).ok_or(INVALID)?;
            count += 1;
            if count > 16384 {
                return Err(LARGE);
            }
            output.push_str(&line[start..hit.start()]);
            pos = line_start;
            for part in &parts {
                let text = match part {
                    Part::Text(t) => t.as_str(),
                    Part::Group(n) => captures.get(*n).map_or("", |m| m.as_str()),
                };
                if output.len() + text.len() > LIMIT {
                    return Err(LARGE);
                }
                output.push_str(text);
            }
            start = hit.end();
            if !flags.contains('g') {
                break;
            }
        }
        output.push_str(&line[start..]);
        if output.len() > LIMIT {
            return Err(LARGE);
        }
    }
    if count == 0 {
        return Err("Совпадений нет");
    }
    if output == old {
        return Err(EMPTY);
    }
    Ok((output, pos))
}
