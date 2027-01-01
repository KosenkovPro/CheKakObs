use super::*;

/// A base fragment names one view. It is not a Markdown heading trail,
/// even if the name contains another '#' or starts with '^'.
pub(super) fn choices<'a>(
    v: &'a Vault,
    from: &'a str,
    q: &'a Query,
    target: &str,
    resolved: Result<String>,
    excluded: &Exclusions,
    cancel: impl Fn() -> bool,
) -> Option<Ranked<'a>> {
    let mut ranked = ranking::Ranking::default();
    let term = q.input.split_once('#')?.1.trim().to_lowercase();
    let decoded = percent_encoding::percent_decode_str(target)
        .decode_utf8()
        .ok()?;
    let mut counts = HashMap::new();
    for path in &v.bases {
        if cancel() {
            return None;
        }
        let base = path.rsplit('/').next()?;
        *counts.entry(base).or_insert(0usize) += 1;
        let wanted = match &resolved {
            Ok(single) => single == path,
            // An ambiguous short name may be completed with a qualified path.
            Err(_) => base == target || base == decoded,
        };
        if !wanted || !safe(path) {
            continue;
        }
        let Ok(source) = v.read_definition(path) else {
            continue;
        };
        let Ok(names) = Vault::view_names(&source) else {
            continue;
        };
        if names.len() > 128 {
            continue;
        }
        let mut occurrences = HashMap::new();
        for name in names.iter().flatten() {
            *occurrences.entry(name).or_insert(0usize) += 1;
        }
        let revision = v.revision(path, source.as_bytes());
        let hidden = excluded.matches(path);
        for name in names.iter().flatten() {
            if cancel() {
                return None;
            }
            if occurrences[name] != 1 || !link_format::valid_view_name(name) {
                continue;
            }
            let lower = name.to_lowercase();
            let fragment = link_format::encode_trail(["", name.as_str()], false);
            let rank = if lower == term {
                0
            } else if lower.starts_with(&term) {
                1
            } else if lower.contains(&term) || fragment[1..].to_lowercase().contains(&term) {
                2
            } else {
                continue;
            };
            ranked.push(
                rank,
                Choice {
                    path: path.clone(),
                    label: name.clone(),
                    link: String::new(),
                    tag_count: None,
                    tag_draft_count: 0,
                    tag_canvas_count: 0,
                    tag_canvas_draft_count: 0,
                    excluded: hidden,
                    alias: None,
                    draft_digest: None,
                    fragment: Some(fragment),
                    anchor: None,
                    target_rows: None,
                    rev: Some(revision.clone()),
                },
                from,
                q.label.as_deref(),
            );
        }
    }
    let (matched, rows) = ranked.finish();
    let rows = rows.map(move |mut row| {
        let base = row.path.rsplit('/').next().unwrap();
        let mut link = address(v, from, &row.path, counts[base] > 1);
        link.push_str(row.fragment.as_deref().unwrap());
        if let Some(alias) = &q.label {
            link.push('|');
            link.push_str(alias);
        }
        row.link = link;
        row
    });
    Some((matched, Box::new(rows)))
}
