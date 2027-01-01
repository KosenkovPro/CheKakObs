//! Bounded read-only projection. Never serialize this over the original YAML.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Read};

/// Read typed frontmatter for automation. No header means an empty mapping,
/// whereas an unreadable header must never silently reduce inventory counts.
pub fn property_values(text: &str) -> crate::Result<BTreeMap<String, Value>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if !text.starts_with("---\n") && !text.starts_with("---\r\n") {
        return Ok(BTreeMap::new());
    }
    let size = text.len() - super::body(text).len();
    if size == 0 || size > 1_048_576 {
        return Err("Не найден конец YAML в пределах 1 МиБ".into());
    }
    let header = &text[..size];
    let mut lines = header.lines();
    lines.next();
    lines.next_back();
    if lines.all(|line| line.trim().is_empty() || line.trim_start().starts_with('#')) {
        return Ok(BTreeMap::new());
    }
    nested(header).ok_or_else(|| "Не удалось однозначно прочитать свойства YAML".into())
}

pub(crate) fn nested(text: &str) -> Option<BTreeMap<String, Value>> {
    mapping(text).map(|(_, properties)| properties)
}

pub(super) fn mapping<T: serde::de::DeserializeOwned>(
    text: &str,
) -> Option<(usize, BTreeMap<String, T>)> {
    let header = &text[..text.len() - super::body(text).len()];
    let (_, rest) = header.split_once('\n')?;
    // Keep the final line break for literal and folded block scalars.
    let end = rest.trim_end_matches(['\n', '\r']).rfind('\n')?;
    let yaml = &rest[..=end];
    if yaml.len() > 1_048_576 {
        return None;
    }
    let mut options = serde_saphyr::Options::default();
    options.reject_unsupported_tags = true;
    options.merge_keys = serde_saphyr::MergeKeyPolicy::Error;
    options.alias_limits.max_alias_expansions_per_anchor = 0;
    let budget = options.budget.as_mut()?;
    budget.max_depth = 24;
    budget.max_nodes = 32768;
    budget.max_documents = 1;
    let props: BTreeMap<String, T> = serde_saphyr::from_str_with_options(yaml, options).ok()?;
    let mut names = BTreeSet::new();
    if props
        .iter()
        .any(|(key, _)| key.is_empty() || !names.insert(key.to_lowercase()))
    {
        return None;
    }
    Some((header.len() - rest.len(), props))
}

pub(crate) const MAX_HEADER: usize = 64 * 1024;
// Reading aliases must not increase the limits used by YAML mutations.
pub(crate) const ALIAS_HEADER: usize = 1 << 20;

/// On success leave the reader immediately after the closing delimiter.
/// A lookahead byte distinguishes a real EOF from a cutoff inside a line.
pub(crate) fn alias_header(reader: &mut impl BufRead) -> std::io::Result<Vec<u8>> {
    header(reader, ALIAS_HEADER)
}

pub(super) fn header(reader: &mut impl BufRead, limit: usize) -> std::io::Result<Vec<u8>> {
    let head = reader.fill_buf()?;
    if head.len() >= 8 {
        let start = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
        if !(start.starts_with(b"---\n") || start.starts_with(b"---\r\n")) {
            return Ok(vec![]);
        }
    }
    let mut bytes = Vec::new();
    let mut limit = limit;
    let mut limited = reader.take((limit + 1) as u64);
    loop {
        let start = bytes.len();
        let n = limited.read_until(b'\n', &mut bytes)?;
        if n == 0 && start == 0 {
            return Ok(vec![]);
        }
        if n == 0 || bytes.len() > limit {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Нет конца YAML в пределах лимита",
            ));
        }
        let line = &bytes[start..];
        if start == 0 {
            let open = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
            // Keep the BOM for revision hashing, but apply the same YAML
            // budget as the editor, which has already removed it.
            if open.len() != line.len() {
                let bom = line.len() - open.len();
                limit += bom;
                limited.set_limit(limited.limit() + bom as u64);
            }
            if !matches!(open, b"---\n" | b"---\r\n") {
                return Ok(vec![]);
            }
        } else {
            let line = line.strip_suffix(b"\n").unwrap_or(line);
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if matches!(line, b"---" | b"...") {
                return Ok(bytes);
            }
        }
    }
}

pub fn aliases(text: &str) -> Vec<String> {
    mention_aliases(text).unwrap_or_default()
}

// A missing alias can change an ambiguous occurrence into a batch edit.
// Distinguish an empty header from one that could not be inspected.
pub(crate) fn read_mention_aliases(reader: &mut impl BufRead) -> Option<Vec<String>> {
    let bytes = alias_header(reader).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    mention_aliases(text)
}

/// Borrow a complete header without copying the Markdown body. An incomplete
/// or oversized header is different from a document with no frontmatter.
pub(crate) fn alias_block(text: &str) -> Option<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if !text.starts_with("---\n") && !text.starts_with("---\r\n") {
        return Some("");
    }
    let prefix = &text[..text.floor_char_boundary((ALIAS_HEADER + 1).min(text.len()))];
    let len = prefix.len() - super::body(prefix).len();
    if len == 0
        || len > ALIAS_HEADER
        || (len == prefix.len() && prefix.len() < text.len() && !prefix.ends_with('\n'))
    {
        return None;
    }
    Some(&prefix[..len])
}

pub(crate) fn mention_aliases(text: &str) -> Option<Vec<String>> {
    let header = alias_block(text)?;
    if header.is_empty() {
        return Some(Vec::new());
    }
    let wanted =
        |key: &str| key.eq_ignore_ascii_case("alias") || key.eq_ignore_ascii_case("aliases");
    let mut seen = BTreeSet::new();
    let mut names = vec![];
    let mut add = |s: &str| {
        let s = s.trim();
        if !s.is_empty()
            && !s.chars().any(char::is_control)
            && seen.insert(crate::file_paths::key(s).into_owned())
        {
            names.push(s.to_string());
        }
    };
    if let Ok(fields) = super::fields(header) {
        for field in fields.into_iter().filter(|f| wanted(&f.key)) {
            for value in field.values {
                add(&value.text);
            }
        }
    } else {
        let fields = nested(header)?;
        for (_, v) in fields.into_iter().filter(|(k, _)| wanted(k)) {
            match v {
                Value::String(s) => add(&s),
                Value::Array(values) => {
                    for v in values {
                        if let Some(s) = v.as_str() {
                            add(s);
                        }
                    }
                }
                _ => (),
            }
        }
    }
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alias_header_budget_excludes_bom_and_never_accepts_a_cutoff_delimiter() {
        let start = "---\naliases: [Harbor]\n# ";
        let tail = "\n---";
        let fill = "x".repeat(ALIAS_HEADER - start.len() - tail.len());
        let exact = format!("\u{feff}{start}{fill}{tail}");
        let mut reader = std::io::BufReader::with_capacity(2, exact.as_bytes());
        assert_eq!(alias_header(&mut reader).unwrap(), exact.as_bytes());
        assert_eq!(aliases(&exact), ["Harbor"]);
        assert_eq!(crate::quick::alias_prefix(exact.chars()), &exact[3..]);
        for suffix in ["x\n---\n", "Я\n---\n", "\nBody"] {
            let oversized = format!("{exact}{suffix}");
            assert!(alias_header(&mut oversized.as_bytes()).is_err());
            assert!(mention_aliases(&oversized).is_none());
            assert!(crate::quick::alias_prefix(oversized.chars()).is_empty());
        }
    }
}
