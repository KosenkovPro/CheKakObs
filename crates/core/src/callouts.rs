use std::ops::Range;

#[derive(Clone, Debug)]
pub struct Callout {
    pub identifier: std::sync::Arc<str>,
    pub kind: &'static str,
    pub fold: Option<bool>, // true when collapsed
}

pub fn callout_icon(kind: &str) -> char {
    match kind {
        "abstract" => '≡',
        "info" => 'ⓘ',
        "todo" => '☑',
        "tip" => '✦',
        "success" => '✓',
        "question" => '?',
        "warning" => '⚠',
        "failure" => '×',
        "danger" => '!',
        "bug" => '⚙',
        "example" => '☷',
        "quote" => '❝',
        _ => '✎',
    }
}

pub fn kind(id: &str) -> &'static str {
    match id {
        "abstract" | "summary" | "tldr" => "abstract",
        "info" => "info",
        "todo" => "todo",
        "tip" | "hint" | "important" => "tip",
        "success" | "check" | "done" => "success",
        "question" | "help" | "faq" => "question",
        "warning" | "caution" | "attention" => "warning",
        "failure" | "fail" | "missing" => "failure",
        "danger" | "error" => "danger",
        "bug" => "bug",
        "example" => "example",
        "quote" | "cite" => "quote",
        _ => "note",
    }
}

#[derive(Default)]
pub(super) struct Quotes {
    stack: Vec<(usize, usize)>,
    previous: usize,
}
#[derive(Default)]
pub(super) struct Quote {
    pub parent: Option<usize>,
    pub header: Option<Callout>,
    pub prefix: usize,
    pub fallback: String,
    marker: Option<(Range<usize>, Range<usize>)>,
}

impl Quotes {
    pub fn parse(&mut self, line: &str, index: usize, code: bool) -> Quote {
        let mut tail = line;
        let mut level = 0;
        let mut skip = 0;
        loop {
            let trimmed = tail.trim_start_matches(' ');
            if tail.len() - trimmed.len() > 3 {
                break;
            }
            let Some(rest) = trimmed.strip_prefix('>') else {
                break;
            };
            tail = rest.strip_prefix([' ', '\t']).unwrap_or(rest);
            level += 1;
            if self.stack.last().is_some_and(|(l, _)| *l >= level) {
                skip = line.len() - tail.len()
            }
        }
        self.stack
            .truncate(self.stack.partition_point(|(l, _)| *l <= level));
        let mut q = Quote {
            parent: self.stack.last().map(|(_, i)| *i),
            ..Default::default()
        };
        if q.parent.is_some() {
            q.prefix = skip
        }
        let first = level > self.previous;
        self.previous = level;
        if !first || code {
            return q;
        }
        let Some((id, rest)) = tail
            .trim_start()
            .strip_prefix("[!")
            .and_then(|s| s.split_once(']'))
        else {
            return q;
        };
        let id_start = line.len() - rest.len() - 1 - id.len();
        let id = id.split('|').next().unwrap_or("").to_ascii_lowercase();
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return q;
        }
        let (fold, title) = match rest.as_bytes().first() {
            Some(b'-') => (Some(true), &rest[1..]),
            Some(b'+') => (Some(false), &rest[1..]),
            _ => (None, rest),
        };
        let close = line.len() - rest.len();
        q.marker = Some((
            id_start..id_start + id.len(),
            close..close + usize::from(fold.is_some()),
        ));
        let title = title.trim_start();
        if title.is_empty() {
            q.fallback = id.clone();
            q.fallback[..1].make_ascii_uppercase()
        }
        q.prefix = line.len() - title.len();
        q.header = Some(Callout {
            kind: kind(&id),
            identifier: id.into(),
            fold,
        });
        self.stack.push((level, index));
        q
    }
}

// Input and selection offsets are UTF-8 bytes, as in the GPUI editor.
pub fn wrap_callout(
    source: &str,
    selection: Range<usize>,
) -> crate::Result<(String, Range<usize>)> {
    let selected = source.get(selection.clone()).ok_or("Проверьте выделение")?;
    crate::check_insertion(source, selection.start, "> [!note]")?;
    let before = &source[..selection.start];
    let after = &source[selection.end..];
    let mut result = String::new();
    if !before.is_empty() && !before.ends_with('\n') {
        result.push('\n')
    }
    if before
        .trim_end_matches('\n')
        .rsplit('\n')
        .next()
        .is_some_and(|s| s.trim_start().starts_with('>'))
        && !before.ends_with("\n\n")
    {
        result.push('\n')
    }
    result.push_str("> [!");
    let start = selection.start + result.len();
    result.push_str("note]\n> ");
    result.push_str(
        &selected
            .strip_suffix('\n')
            .unwrap_or(selected)
            .replace('\n', "\n> "),
    );
    if selected.ends_with('\n') || (!after.is_empty() && !after.starts_with('\n')) {
        result.push('\n')
    }
    if after.trim_start_matches('\n').trim_start().starts_with('>') && !after.starts_with("\n\n") {
        result.push('\n')
    }
    Ok((result, start..start + 4))
}

/// Resolve each active caret to the innermost callout via the same stack
/// used by reading and Live Preview. Only the ID or fold flag is replaced.
fn markers(
    source: &str,
    selections: &[(Range<usize>, bool)],
) -> crate::Result<Vec<(Range<usize>, Range<usize>)>> {
    use std::collections::{BTreeMap, BTreeSet};
    let body = crate::properties::body(source);
    let base = source.len() - body.len();
    let mut carets = BTreeSet::new();
    for (r, rev) in selections {
        source.get(r.clone()).ok_or("Недопустимое выделение")?;
        let pos = if *rev || r.is_empty() {
            r.start
        } else if source[..r.end].ends_with('\n') {
            r.end - 1
        } else {
            r.end
        };
        crate::templates::check_body_position(source, pos)?;
        carets.insert(pos);
    }
    let visible = crate::references::mask_code(body);
    let mut quotes = Quotes::default();
    let mut headers = BTreeMap::new();
    let mut targets = BTreeSet::new();
    let mut offset = base;
    let mut comment = false;
    let outside = "Поместите каждый курсор в заголовок или текст выноски";
    for line in body.split_inclusive('\n') {
        let raw = line.trim_end_matches(['\r', '\n']);
        let masked = &visible[offset - base..offset - base + raw.len()];
        let quote = quotes.parse(
            if !comment && masked.trim_start().starts_with('>') {
                raw
            } else {
                ""
            },
            offset,
            false,
        );
        if masked.matches("%%").count() % 2 == 1 {
            comment = !comment;
        }
        let owner = if let Some((id, flag)) = quote.marker {
            headers.insert(
                offset,
                (
                    offset + id.start..offset + id.end,
                    offset + flag.start..offset + flag.end,
                ),
            );
            Some(offset)
        } else {
            quote.parent
        };
        while carets.first().is_some_and(|&pos| {
            pos < offset + line.len() || (pos == source.len() && !line.ends_with('\n'))
        }) {
            targets.insert(owner.ok_or(outside)?);
            carets.pop_first();
        }
        if carets.is_empty() {
            break;
        }
        offset += line.len();
    }
    if targets.is_empty() || !carets.is_empty() {
        return Err(outside.into());
    }
    targets
        .into_iter()
        .map(|at| headers.remove(&at).ok_or_else(|| outside.into()))
        .collect()
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct CalloutContext {
    pub count: usize,
    /// Common visual type, resolving aliases and custom fallback as in reading.
    pub kind: Option<&'static str>,
    /// None means mixed. Fixed callouts use an empty flag.
    pub flag: Option<&'static str>,
}

pub fn callout_context(
    source: &str,
    selections: &[(Range<usize>, bool)],
) -> Option<CalloutContext> {
    let targets = markers(source, selections).ok()?;
    let count = targets.len();
    let mut values = targets.into_iter().map(|(id, flag)| {
        let name = kind(&source[id].to_ascii_lowercase());
        let flag = match &source[flag] {
            "+" => "+",
            "-" => "-",
            _ => "",
        };
        (name, flag)
    });
    let (first, flag) = values.next()?;
    let mut result = CalloutContext {
        count,
        kind: Some(first),
        flag: Some(flag),
    };
    for (name, mode) in values {
        if first != name {
            result.kind = None;
        }
        if flag != mode {
            result.flag = None;
        }
    }
    Some(result)
}

pub fn edit_callouts(
    source: &str,
    selections: &[(Range<usize>, bool)],
    action: &str,
) -> crate::Result<crate::FormatEdit> {
    if !matches!(action, "+" | "-" | "" | "select") && kind(action) != action {
        return Err("Неизвестный тип выноски".into());
    }
    let mut changes = Vec::new();
    let mut ids = Vec::new();
    for (id, flag) in markers(source, selections)? {
        if action == "select" {
            ids.push((id, false));
            continue;
        }
        let range = if matches!(action, "+" | "-" | "") {
            flag
        } else {
            id
        };
        if &source[range.clone()] != action {
            // Removing the fold flag must not reinterpret a leading sign
            // in the original title as a new flag.
            let value = if action.is_empty() && source[range.end..].starts_with(['+', '-']) {
                " "
            } else {
                action
            };
            changes.push((range, value.to_owned()));
        }
    }
    if changes.is_empty() {
        return Ok(crate::FormatEdit {
            range: 0..0,
            text: String::new(),
            selections: if ids.is_empty() {
                selections.to_vec()
            } else {
                ids
            },
        });
    }
    crate::lines::apply_prefixes(source, selections, changes, false)
}
