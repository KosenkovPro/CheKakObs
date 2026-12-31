//! Optional, read-only snapshot of saved references before archiving an attachment.
use crate::{Vault, access, defined_links, references};

#[derive(Default)]
pub struct AttachmentUsage {
    pub scanned: usize,
    pub skipped: usize,
    pub direct: usize,
    pub ambiguous: usize,
    pub redirected: usize,
    pub rows: Vec<AttachmentSource>,
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentSource {
    pub path: String,
    pub direct: usize,
    pub ambiguous: usize,
    pub redirected: usize,
    pub skipped: bool,
}

impl Vault {
    /// Does not inspect open buffers or follow embeds. An ambiguous basename
    /// counts even when the graph happens to prefer a different candidate.
    pub fn attachment_usage(
        &self,
        path: &str,
        cancel: impl Fn() -> bool,
    ) -> Option<AttachmentUsage> {
        self.local_media(path)?;
        let mut after = self.clone();
        after.assets.remove(path);
        let mut result = AttachmentUsage::default();
        for source in self.paths.iter().chain(&self.canvases) {
            if cancel() {
                return None;
            }
            let mut row = AttachmentSource::default();
            let read = self
                .checked_entry(source)
                .and_then(|p| access::read_copy_limited(&p, 8 << 20))
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok());
            let text = read
                .as_deref()
                .map(|s| s.strip_prefix('\u{feff}').unwrap_or(s));
            match text {
                Some(text) if self.paths.contains(source) => {
                    row.markdown(self, &after, source, text, path, &cancel)?;
                }
                Some(text) => {
                    let board = serde_json::from_str::<serde_json::Value>(text).ok();
                    if let Some(nodes) = board.as_ref().and_then(|b| b["nodes"].as_array()) {
                        for node in nodes {
                            if cancel() {
                                return None;
                            }
                            match node["type"].as_str() {
                                Some("file") => match node["file"].as_str() {
                                    Some(file) => row.direct += usize::from(file == path),
                                    None => row.skipped = true,
                                },
                                Some("text") => match node["text"].as_str() {
                                    Some(s) => {
                                        row.markdown(self, &after, source, s, path, &cancel)?
                                    }
                                    None => row.skipped = true,
                                },
                                Some("link" | "group") => {}
                                _ => row.skipped = true,
                            }
                        }
                    } else {
                        row.skipped = true;
                    }
                }
                None => row.skipped = true,
            }
            result.scanned += 1;
            result.skipped += usize::from(row.skipped);
            result.direct += row.direct;
            result.ambiguous += row.ambiguous;
            result.redirected += row.redirected;
            if row.skipped || row.direct + row.ambiguous > 0 {
                row.path = source.clone();
                result.rows.push(row);
            }
        }
        Some(result)
    }
}

impl AttachmentSource {
    fn markdown(
        &mut self,
        before: &Vault,
        after: &Vault,
        source: &str,
        text: &str,
        path: &str,
        cancel: &impl Fn() -> bool,
    ) -> Option<()> {
        for (_, _, raw) in defined_links::occurrences(text) {
            if cancel() {
                return None;
            }
            let link = references::logical(raw);
            let name = references::path_part(&link).trim();
            let found = before.attachment_with(source, name, |short| {
                let mut candidates = before.attachment_candidates(short);
                let first = candidates.next()?;
                if candidates.next().is_some() {
                    let leaf = path.rsplit('/').next().unwrap();
                    Some(Err(
                        crate::file_paths::key(leaf) == crate::file_paths::key(short)
                    ))
                } else {
                    Some(Ok(first.to_owned()))
                }
            });
            match found {
                Some(Ok(target)) if target == path => self.direct += 1,
                Some(Err(true)) => self.ambiguous += 1,
                _ => continue,
            }
            // Navigation may now pick a sole surviving attachment, or a note
            // named e.g. photo.jpg.md. Keep reserved invalid targets blocked.
            let redirected = match after.file_target(source, &link) {
                Some(result) => result.is_ok(),
                None => after.link_targets(source, &link).len() == 1,
            };
            self.redirected += usize::from(redirected);
        }
        Some(())
    }
}
