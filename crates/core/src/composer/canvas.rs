use super::*;
use crate::board::Kind;

impl Rewriter<'_> {
    pub(super) fn reference_warnings(
        &self,
        result: &str,
        remaining: &str,
        check: impl Fn() -> Result<()>,
    ) -> Result<Vec<String>> {
        let mut source_outline = None;
        let mut dest_outline = None;
        let mut cache = std::collections::HashMap::new();
        let changed = |file: &str, subpath: &str| {
            let source = file == self.req.from;
            if !source && file != self.req.to {
                return false;
            }
            if source && self.req.selection.is_none()
                || !source && self.req.mode == PlacementMode::New
            {
                return true;
            }
            let Some(fragment) = subpath.strip_prefix('#') else {
                return false;
            };
            *cache
                .entry((source, fragment.to_owned()))
                .or_insert_with(|| {
                    let headings = if source {
                        source_outline.get_or_insert_with(|| navigation_outline(remaining))
                    } else {
                        dest_outline.get_or_insert_with(|| navigation_outline(result))
                    };
                    self.routes.reference_changed(source, fragment, headings)
                })
        };
        scan(self.old, self.next, self.req, check, changed)
    }
}

pub(super) fn heading_warnings(
    vault: &Vault,
    req: &ComposeRequest,
    before: &[references::NavigationHeading],
    after: &[references::NavigationHeading],
    index: usize,
    check: impl Fn() -> Result<()>,
) -> Result<Vec<String>> {
    let old = references::heading_key(&before[index].title);
    let new = references::heading_key(&after[index].title);
    let mut cache = std::collections::HashMap::new();
    scan(vault, vault, req, check, |file, subpath| {
        if file != req.from {
            return false;
        }
        let Some(fragment) = subpath.strip_prefix('#') else {
            return false;
        };
        if let Some(&known) = cache.get(fragment) {
            return known;
        }
        let Ok(decoded) = percent_encoding::percent_decode_str(fragment).decode_utf8() else {
            return false;
        };
        if decoded.starts_with('^') {
            return false;
        }
        // Only this heading changed. A fragment can name it directly, through
        // a parent chain or by a literal hash in a hand-written title.
        let literal = references::heading_key(decoded.trim());
        if literal != old
            && literal != new
            && !references::heading_fragment_parts(fragment)
                .is_some_and(|parts| parts.iter().any(|name| name == &old || name == &new))
        {
            return false;
        }
        let changed = references::navigation_range(before, fragment)
            != references::navigation_range(after, fragment);
        cache.insert(fragment.to_owned(), changed);
        changed
    })
}

// File nodes use vault-relative paths. Text nodes and Bases expressions
// use the note resolver. Neither document type is rewritten by Composer.
fn scan(
    old: &Vault,
    next: &Vault,
    req: &ComposeRequest,
    check: impl Fn() -> Result<()>,
    mut changed: impl FnMut(&str, &str) -> bool,
) -> Result<Vec<String>> {
    let mut warnings = Vec::new();
    let short = |s: &str| {
        s.chars()
            .take(120)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
    };
    for path in &old.canvases {
        check()?;
        let board = match old.board(path) {
            Ok(board) => board,
            Err(reason) => {
                warnings.push(format!("{path} · не удалось проверить карточки · {reason}"));
                continue;
            }
        };
        for node in board.nodes {
            check()?;
            let mut warn = |link: &str| {
                warnings.push(format!(
                    "{path} · карточка {} · проверьте ссылку {}",
                    short(&node.id),
                    short(link)
                ));
            };
            match node.kind {
                Kind::File { file, subpath } => {
                    let part = subpath.as_deref().unwrap_or_default();
                    if changed(&file, part) {
                        warn(&format!("{file}{part}"));
                    }
                }
                Kind::Text { text } => {
                    let mut seen = std::collections::HashSet::new();
                    for (_, _, raw) in crate::defined_links::occurrences(&text) {
                        check()?;
                        let name = references::path_part(raw);
                        if name.is_empty() || name.contains(':') || name.starts_with("//") {
                            continue;
                        }
                        let addr = references::address(raw);
                        let part = &addr[name.len()..];
                        if req.heading.is_some() && (part.is_empty() || !seen.insert(addr)) {
                            continue;
                        }
                        let before = old.resolve(path, raw);
                        if (req.heading.is_none() && before != next.resolve(path, raw))
                            || before.as_deref().is_some_and(|file| changed(file, part))
                        {
                            warn(addr);
                            if req.heading.is_none() {
                                break;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    for path in &old.bases {
        check()?;
        let refs = old.base_references(path);
        let Ok(refs) = refs else {
            warnings.push(format!(
                "{path} · не удалось проверить фильтры и формулы Bases"
            ));
            continue;
        };
        for place in refs.incomplete {
            warnings.push(format!(
                "{path} · {} · не все ссылки удалось проверить",
                short(&place)
            ));
        }
        for (place, raw) in refs.references {
            check()?;
            let name = references::path_part(&raw);
            if name.is_empty() || name.contains(':') || name.starts_with("//") {
                continue;
            }
            let before = old.resolve(path, &raw);
            let part = &references::address(&raw)[name.len()..];
            // hasLink() is relative to each row, so a short name may
            // point to a different file than the one beside the base.
            let decoded = percent_encoding::percent_decode_str(name).decode_utf8_lossy();
            let possible = [&req.from, &req.to].into_iter().any(|file| {
                let leaf = file.rsplit('/').next().unwrap_or(file);
                [name, decoded.as_ref()].into_iter().any(|candidate| {
                    candidate == file
                        || candidate == leaf
                        || Some(candidate) == leaf.strip_suffix(".md")
                        || Some(candidate) == file.strip_suffix(".md")
                }) && changed(file, part)
            });
            if (req.heading.is_none() && before != next.resolve(path, &raw))
                || possible
                || before.as_deref().is_some_and(|file| changed(file, part))
            {
                warnings.push(format!(
                    "{path} · {} · проверьте ссылку {}",
                    short(&place),
                    short(&raw)
                ));
            }
        }
    }
    Ok(warnings)
}
