use super::*;
use crate::board::Kind;

impl Rewriter<'_> {
    pub(super) fn reference_warnings(
        &self,
        result: &str,
        remaining: &str,
        check: impl Fn() -> Result<()>,
    ) -> Result<Vec<String>> {
        let mut warnings = Vec::new();
        let mut source_outline = None;
        let mut dest_outline = None;
        let mut cache = std::collections::HashMap::new();
        let mut changed = |file: &str, subpath: &str| {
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
                        source_outline.get_or_insert_with(|| outline(remaining))
                    } else {
                        dest_outline.get_or_insert_with(|| outline(result))
                    };
                    self.routes.reference_changed(source, fragment, headings)
                })
        };
        let short = |s: &str| {
            s.chars()
                .take(120)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>()
        };
        for path in &self.old.canvases {
            check()?;
            let board = match self.old.board(path) {
                Ok(board) => board,
                Err(reason) => {
                    warnings.push(format!("{path} · не удалось проверить карточки · {reason}"));
                    continue;
                }
            };
            for node in board.nodes {
                check()?;
                let hit = match node.kind {
                    // File nodes hold literal paths relative to the vault root.
                    Kind::File { file, subpath } => {
                        let part = subpath.as_deref().unwrap_or_default();
                        changed(&file, part).then(|| format!("{file}{part}"))
                    }
                    Kind::Text { text } => {
                        crate::defined_links::occurrences(&text).find_map(|(_, _, raw)| {
                            let name = references::path_part(raw);
                            if name.is_empty() || name.contains(':') || name.starts_with("//") {
                                return None;
                            }
                            let before = self.old.resolve(path, raw);
                            let after = self.next.resolve(path, raw);
                            let addr = references::address(raw);
                            let affected = before != after
                                || before
                                    .as_deref()
                                    .is_some_and(|file| changed(file, &addr[name.len()..]));
                            affected.then(|| addr.to_owned())
                        })
                    }
                    _ => None,
                };
                if let Some(link) = hit {
                    warnings.push(format!(
                        "{path} · карточка {} · проверьте ссылку {}",
                        short(&node.id),
                        short(&link)
                    ));
                }
            }
        }
        for path in &self.old.bases {
            check()?;
            let refs = self.old.base_references(path);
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
                let before = self.old.resolve(path, &raw);
                let after = self.next.resolve(path, &raw);
                let part = &references::address(&raw)[name.len()..];
                // hasLink() is relative to each row, so a short name may
                // point to a different file than the one beside the base.
                let possible = [&self.req.from, &self.req.to].into_iter().any(|file| {
                    let leaf = file.rsplit('/').next().unwrap_or(file);
                    (name == file
                        || name == leaf
                        || Some(name) == leaf.strip_suffix(".md")
                        || Some(name) == file.strip_suffix(".md"))
                        && changed(file, part)
                });
                if before != after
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
}
