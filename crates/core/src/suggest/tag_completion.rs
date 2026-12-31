use super::*;
use std::cmp::Reverse;

/// The token may still be empty or end with a slash. Probe the same Markdown
/// visibility rules as the tag index with a valid temporary name.
pub(super) fn query(text: &str, at: usize) -> Option<Query> {
    static TOKEN: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^#[\pL\pM\pN\p{So}\p{Sk}\x{200D}_/-]*").unwrap());
    let prefix = text.get(..at)?;
    let start = prefix.rfind('#')?;
    if at - start > 1025
        || prefix[..start]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace() && !matches!(c, '(' | '[' | '{' | '>'))
    {
        return None;
    }
    let end = start + TOKEN.find(&text[start..])?.end();
    if end < at || end - start > 1025 || templates::check_body_position(text, start).is_err() {
        return None;
    }
    let line = prefix[..start].rsplit('\n').next()?;
    if line.rfind("[[").is_some_and(|i| !line[i..].contains("]]")) {
        return None;
    }
    let mut probe = text.to_owned();
    probe.replace_range(start..end, "#x");
    if !tags::occurrences(&probe)
        .iter()
        .any(|tag| tag.span.start == start)
    {
        return None;
    }
    Some(Query {
        at,
        range: start..end,
        input: text[start + 1..at].into(),
        tag: true,
        names_only: false,
        existing_only: true,
        label: None,
    })
}

#[derive(Default)]
pub(super) struct Cache {
    root: PathBuf,
    files: HashMap<String, (Stamp, Instant, Vec<String>)>,
}

fn distinct(text: &str, skip: Option<&Range<usize>>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    tags::occurrences(text)
        .into_iter()
        .filter(|t| skip != Some(&t.span) && seen.insert(t.name.to_lowercase()))
        .map(|t| t.name)
        .collect()
}

impl Cache {
    pub(super) fn complete<'a>(
        &mut self,
        v: &Vault,
        from: &'a str,
        draft: &str,
        q: &Query,
        excluded: &Exclusions,
        cancel: impl Fn() -> bool,
    ) -> Option<Ranked<'a>> {
        if self.root != v.root {
            self.root = v.root.clone();
            self.files.clear();
        }
        let mut scan = Scan::default();
        let needle = q.input.to_lowercase();
        let mut hits = HashMap::<String, (String, usize, bool)>::new();
        // Property suggestions omit values already present in the tag list.
        // Do this before ranking so a long list cannot crowd out new values.
        let mut existing = std::collections::HashSet::new();
        if q.range.is_empty()
            && let Ok(fields) = properties::fields(draft)
        {
            for field in fields.into_iter().filter(|f| tags::tag_key(&f.key)) {
                for value in field.values {
                    if let Some(name) = tags::property_tag(&field.key, &value.text) {
                        existing.insert(name.to_lowercase());
                    }
                }
            }
        }
        for path in &v.paths {
            if cancel() {
                return None;
            }
            let local;
            let names = if path == from {
                local = distinct(draft, Some(&q.range));
                &local
            } else {
                let stamp = scan.stamp(&v.root, path);
                if let Some((old, time, names)) = self.files.get(path)
                    && Some(*old) == stamp
                    && time.elapsed() < Duration::from_secs(300)
                {
                    names
                } else {
                    let Ok(file) = v.checked(path) else { continue };
                    let Ok(raw) = fs::read_to_string(file) else {
                        continue;
                    };
                    local = distinct(
                        &raw.trim_start_matches('\u{feff}').replace("\r\n", "\n"),
                        None,
                    );
                    if let Some(stamp) = stamp
                        && (self.files.len() < 200_000 || self.files.contains_key(path))
                    {
                        self.files
                            .insert(path.clone(), (stamp, Instant::now(), local.clone()));
                    }
                    &local
                }
            };
            let hidden = excluded.matches(path);
            for name in names {
                let key = name.to_lowercase();
                if !key.contains(&needle) || existing.contains(&key) {
                    continue;
                }
                let row = hits.entry(key).or_insert_with(|| (name.clone(), 0, hidden));
                if row.2 && !hidden {
                    row.0.clone_from(name);
                }
                row.1 += 1;
                row.2 &= hidden;
            }
        }
        let mut ranked = Vec::new();
        let segment = format!("/{needle}");
        let current = draft
            .get(q.range.clone())
            .unwrap_or_default()
            .to_lowercase();
        for (key, (name, count, hidden)) in hits {
            if cancel() {
                return None;
            }
            let link = format!("#{name}");
            let exact = if q.range.is_empty() {
                needle == key
            } else {
                current.strip_prefix('#') == Some(key.as_str())
            };
            let rank = if key.starts_with(&needle) {
                0
            } else if key.contains(&segment) {
                1
            } else {
                2
            };
            ranked.push((!exact, hidden, rank, Reverse(count), key, link));
        }
        ranked.sort_unstable();
        let matched = ranked.len();
        let mut bytes = 0;
        let rows = ranked.into_iter().enumerate().map_while(
            move |(i, (_, excluded, _, Reverse(count), _, link))| {
                bytes += 2 * std::mem::size_of::<Choice>() + from.len() + 2 * link.len();
                if bytes > ranking::RESULT_BYTES && i > 0 {
                    return None;
                }
                Some(Choice {
                    path: from.into(),
                    label: link.clone(),
                    link,
                    excluded,
                    tag_count: Some(count),
                    alias: None,
                    fragment: None,
                    anchor: None,
                    target_rows: None,
                    rev: None,
                })
            },
        );
        Some((matched, Box::new(rows)))
    }
}
