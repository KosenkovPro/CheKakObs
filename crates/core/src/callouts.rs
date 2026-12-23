use std::ops::Range;

#[derive(Clone, Debug)]
pub struct Callout {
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

fn kind(id: &str) -> &'static str {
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
        let title = title.trim_start();
        if title.is_empty() {
            q.fallback = id.clone();
            q.fallback[..1].make_ascii_uppercase()
        }
        q.prefix = line.len() - title.len();
        q.header = Some(Callout {
            kind: kind(&id),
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
