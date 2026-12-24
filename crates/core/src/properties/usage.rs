//! Read-only impact report for saved searches and fenced queries.
use crate::{Bookmark, MarkItem, Result, Vault, Workspace, bases::PropertyUsage};
use std::io::Read;

struct Queries<'a> {
    originals: &'a [&'a str],
    target: &'a str,
    folded: [String; 2],
    report: &'a mut PropertyUsage,
}

impl Queries<'_> {
    fn search(&mut self, place: &str, query: &str, case: bool) {
        let term = query.trim();
        if term.is_empty() {
            self.report.warn(place);
            return;
        }
        let affected = crate::search::affected_by_rename(term, case, self.originals, self.target);
        match affected {
            Ok(false) => {}
            Err(_) => self.report.warn(place),
            Ok(true) if self.report.searches.len() >= PropertyUsage::LIMIT => {
                self.report.omitted += 1
            }
            Ok(true) => {
                let mode = if case {
                    " · с учётом регистра"
                } else {
                    ""
                };
                self.report.searches.push(format!("{place}{mode} · {term}"));
            }
        }
    }

    fn bookmarks(&mut self, workspace: &Workspace) {
        for (i, row) in workspace.mark_rows().into_iter().enumerate() {
            let MarkItem::Target(mark) = row.item else {
                continue;
            };
            let title = if row.title.is_empty() {
                format!("Закладка {}", i + 1)
            } else {
                format!(
                    "Закладка «{}»",
                    row.title.chars().take(80).collect::<String>()
                )
            };
            match mark {
                Bookmark::Search {
                    term,
                    case_sensitive,
                } => self.search(&title, &term, case_sensitive),
                Bookmark::Graph(graph) => {
                    let state = graph.state();
                    if !state.options.query.trim().is_empty() {
                        self.search(&format!("{title} · граф"), &state.options.query, false);
                    }
                    for (n, group) in state.groups.iter().enumerate() {
                        if !group.query.trim().is_empty() {
                            self.search(
                                &format!("{title} · группа графа {}", n + 1),
                                &group.query,
                                false,
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn blocks(&mut self, path: &str, text: &str, cancel: &impl Fn() -> bool) -> Result<()> {
        // Use the Markdown scanner, independently of the visible block quotas.
        if !(text.contains("~~~") || text.contains("\x60\x60\x60"))
            || !(text.contains("query") || text.contains("base"))
        {
            return Ok(());
        }
        let mut blocks = Vec::new();
        let _ = crate::references::scan_code(text, Some(&mut blocks));
        for block in blocks {
            if cancel() {
                return Err("Просмотр отменён".into());
            }
            if !matches!(block.language.as_str(), "base" | "query") {
                continue;
            }
            let location = format!("{path} · строка {} · {}", block.start + 1, block.language);
            if block.language == "query" {
                self.search(&location, &block.text, false);
            } else {
                self.report.inspect(
                    [&self.folded[0], &self.folded[1]],
                    &location,
                    Some(&block.text),
                );
            }
        }
        Ok(())
    }
}

impl Vault {
    pub(super) fn review_property_queries(
        &self,
        report: &mut PropertyUsage,
        workspace: &Workspace,
        originals: &[&str],
        target: &str,
        cancel: &impl Fn() -> bool,
    ) -> Result<()> {
        let Some(first) = originals.first() else {
            return Ok(());
        };
        let mut queries = Queries {
            originals,
            target,
            folded: [first.to_lowercase(), target.to_lowercase()],
            report,
        };
        queries.bookmarks(workspace);
        let mut buffer = String::new();
        const MAX: u64 = 16 * 1024 * 1024;
        for path in &self.paths {
            if cancel() {
                return Err("Просмотр отменён".into());
            }
            buffer.clear();
            let read = self.checked(path).and_then(|file| {
                let mut file = std::fs::File::open(file).map_err(crate::err)?.take(MAX + 1);
                file.read_to_string(&mut buffer).map_err(crate::err)
            });
            match read {
                Ok(n) if n as u64 > MAX => queries.report.warn(&format!("{path} · больше 16 МиБ")),
                Err(_) => queries.report.warn(&format!("{path} · ошибка чтения")),
                Ok(_) => queries.blocks(
                    path,
                    buffer.strip_prefix('\u{feff}').unwrap_or(&buffer),
                    cancel,
                )?,
            }
        }
        Ok(())
    }
}
