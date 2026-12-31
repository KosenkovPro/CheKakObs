//! Read-only review of documents excluded from Markdown rewriting.
use super::{Names, RenamePlan, Result, Vault};

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct DocumentLink {
    pub path: String,
    pub place: String,
    pub target: String,
    pub before: Option<String>,
    pub expected: Option<String>,
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative_before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative_after: Option<String>,
}

fn label(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect()
}

struct Findings<'a> {
    path: &'a str,
    plan: &'a RenamePlan,
    links: Vec<DocumentLink>,
}

impl Findings<'_> {
    fn record(&mut self, place: &str, target: &str, before: Option<String>, after: Option<String>) {
        self.record_candidates(place, target, before, after, None, None);
    }

    fn record_candidates(
        &mut self,
        place: &str,
        target: &str,
        before: Option<String>,
        after: Option<String>,
        alternative_before: Option<(&str, bool)>,
        alternative_after: Option<(&str, bool)>,
    ) {
        let expected = before
            .as_ref()
            .map(|p| self.plan.remap(p).unwrap_or_else(|| p.clone()));
        if before == after
            && before == expected
            && before.is_some()
            && !alternative_before.is_some_and(|(_, affected)| affected)
            && !alternative_after.is_some_and(|(_, added)| added)
            && alternative_before.map(|(path, _)| path) == alternative_after.map(|(path, _)| path)
        {
            return;
        }
        self.links.push(DocumentLink {
            path: self.path.into(),
            place: place.into(),
            target: target.into(),
            before,
            expected,
            after,
            alternative_before: alternative_before.map(|(path, _)| path.to_owned()),
            alternative_after: alternative_after.map(|(path, _)| path.to_owned()),
        });
    }

    fn reference(
        &mut self,
        vault: &Vault,
        next: &Vault,
        names: &(Names<'_>, Names<'_>),
        place: &str,
        link: &str,
    ) {
        let old = crate::references::path_part(link);
        if old.is_empty() || old.contains(':') || old.starts_with("//") {
            return;
        }
        let after = self.plan.remap(self.path);
        let after = after.as_deref().unwrap_or(self.path);
        let before_note = names.0.note(vault, self.path, old);
        let after_note = names.1.note(next, after, old);
        if before_note.is_some() || after_note.is_some() {
            let previous = before_note
                .as_deref()
                .filter(|path| !crate::references::qualified(old, path))
                .and_then(|path| names.0.conflict(path));
            let projected = after_note
                .as_deref()
                .filter(|path| !crate::references::qualified(old, path))
                .and_then(|path| names.1.conflict(path));
            self.record_candidates(place, link, before_note, after_note, previous, projected);
        }
        let original = names.0.attachment(vault, self.path, old);
        let destination = names.1.attachment(next, after, old);
        if original.is_none() && destination.is_none() {
            return;
        }
        let previous = original.as_ref().and_then(|r| r.as_ref().err()).copied();
        let projected = destination.as_ref().and_then(|r| r.as_ref().err()).copied();
        if let (Some((a, false)), Some((b, false))) = (previous, projected)
            && a == b
        {
            return;
        }
        self.record_candidates(
            place,
            link,
            original.and_then(|r| r.ok()),
            destination.and_then(|r| r.ok()),
            previous,
            projected,
        );
    }
}

impl Vault {
    pub(super) fn review_document_links(
        &self,
        next: &Self,
        plan: &mut RenamePlan,
        names: &(Names<'_>, Names<'_>),
    ) -> Result<()> {
        let moved_boards = self
            .canvases
            .iter()
            .filter(|path| plan.remap(path).is_some())
            .count();
        if moved_boards != 0 {
            plan.warnings.push(format!(
                "Перенос холстов · {moved_boards}. Снимки доступны по журналу переноса, пока прежний путь свободен. Локальная отмена сохранится при совпадении содержимого."
            ));
        }
        for path in self.canvases.iter().chain(&self.bases) {
            let raw = self.read_indexed_text(self.checked_entry(path)?)?;
            let mut found = Findings {
                path,
                plan,
                links: Vec::new(),
            };
            let canvas = self.canvases.contains(path);
            if canvas {
                let json =
                    serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}'))
                        .ok();
                let Some(nodes) = json.as_ref().and_then(|doc| doc["nodes"].as_array()) else {
                    plan.warnings
                        .push(format!("{path} · Не удалось проверить карточки Canvas"));
                    continue;
                };
                for (i, node) in nodes.iter().enumerate() {
                    let number = (i + 1).to_string();
                    let place = node["id"]
                        .as_str()
                        .map(|id| format!("#{number} · {}", label(id)))
                        .unwrap_or(number);
                    match node["type"].as_str() {
                        Some(kind @ ("group" | "file")) => {
                            // JSON Canvas stores literal vault paths, including # and %.
                            let key = if kind == "group" {
                                "background"
                            } else {
                                "file"
                            };
                            if let Some(file) = node[key].as_str() {
                                let exact = |v: &Self| {
                                    v.paths
                                        .get(file)
                                        .or_else(|| v.assets.get(file))
                                        .or_else(|| v.canvases.get(file))
                                        .cloned()
                                };
                                let before = exact(self);
                                let after = exact(next);
                                if before.is_some() || after.is_some() {
                                    found.record(&format!("{place} · {key}"), file, before, after);
                                }
                            }
                        }
                        Some("text") => {
                            if let Some(text) = node["text"].as_str() {
                                let breaks =
                                    text.match_indices('\n').map(|(i, _)| i).collect::<Vec<_>>();
                                for (span, _, link) in crate::defined_links::occurrences(text) {
                                    let line = breaks.partition_point(|&i| i < span.start) + 1;
                                    found.reference(
                                        self,
                                        next,
                                        names,
                                        &format!("{place} · L{line}"),
                                        link,
                                    );
                                }
                            }
                        }
                        _ => {}
                    }
                }
            } else if let Ok(review) = Self::base_references_in(&raw) {
                for (place, folder) in review.folders {
                    let root = format!("{}/", folder.trim_matches('/'));
                    let before = self.folders.get(&root).cloned();
                    let after = next.folders.get(&root).cloned();
                    if before.is_some() || after.is_some() {
                        found.record(&place, &folder, before, after);
                    }
                }
                for (place, link) in review.references {
                    found.reference(self, next, names, &place, &link);
                }
                for place in review.incomplete {
                    found.record(&place, "", None, None);
                }
            } else {
                plan.warnings
                    .push(format!("{path} · Не удалось проверить ссылки Bases"));
                continue;
            }
            let links = found.links;
            if !links.is_empty() {
                let kind = if canvas { "Canvas" } else { "Bases" };
                let examples = links
                    .iter()
                    .take(3)
                    .map(|item| {
                        let target = if item.target.is_empty() {
                            "требуется ручная проверка".into()
                        } else {
                            label(&item.target)
                        };
                        format!("{} → {target}", label(&item.place))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                plan.warnings.push(format!("{path} · Проверьте ссылки в {kind} ({}). Документ останется без изменений · {examples}", links.len()));
                plan.dependencies.extend(links);
            } else if raw.contains(&plan.from) || plan.batch.keys().any(|from| raw.contains(from)) {
                plan.warnings
                    .push(format!("{path} · Canvas или Bases останется без изменений"));
            }
        }
        Ok(())
    }
}
