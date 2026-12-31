//! Session-local file recovery browser. Archive searches and preview reads
//! run on a worker; no vault file is opened for writing by a read request.
use super::*;
use vault::{RecoveryCatalog, RecoveryPreview, RecoveryVersion};

const STALE: &str = "Archive snapshot expired. Start a new paths or versions request";
#[derive(Default, Clone)]
pub(super) struct Browser {
    session: std::sync::Weak<()>,
    generation: u64,
    token: String,
    catalog: Option<Arc<RecoveryCatalog>>,
    query: String,
    matches: Arc<Vec<usize>>,
    path: Option<String>,
    versions: Arc<Vec<RecoveryVersion>>,
    skipped: usize,
    preview: Option<(usize, Arc<RecoveryPreview>)>,
}

impl Browser {
    fn advance(&mut self, stage: &str) {
        self.generation = self.generation.wrapping_add(1);
        self.token = digest_hex(&format!(
            "archive/{:p}/{}/{stage}/{:?}",
            self.session.as_ptr(),
            self.generation,
            self.path
        ));
    }

    pub(super) fn read(
        &mut self,
        v: &Vault,
        session: &Arc<()>,
        a: &Value,
        cancelled: impl Fn() -> bool,
    ) -> Reply {
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let start = offset == 0 && a.get("itemOffset").is_none();
        if a.get("token").is_none() {
            if !start || a["operation"] == "preview" {
                return Err(STALE);
            }
            *self = Self {
                session: Arc::downgrade(session),
                generation: self.generation,
                ..Default::default()
            };
        } else if self.token.is_empty()
            || a["token"] != self.token
            || !self.session.ptr_eq(&Arc::downgrade(session))
        {
            return Err(STALE);
        }
        let mut reply = match a["operation"].as_str() {
            Some("paths") => {
                check_parameters(a, &["query", "offset", "limit", "itemOffset"])?;
                if a.get("path").is_some() {
                    return Err(STALE);
                }
                if self.path.is_some() {
                    if self.catalog.is_none() || self.preview.is_some() {
                        return Err(STALE);
                    }
                    self.path = None;
                    self.versions = Arc::default();
                    self.skipped = 0;
                    self.advance("paths");
                }
                let query = a["query"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .replace('\\', "/")
                    .to_lowercase();
                if self.catalog.is_none() {
                    let catalog = v
                        .recovery_catalog(&cancelled)
                        .map_err(|_| "Cannot read archive catalog")?;
                    let mut matches = Vec::new();
                    for (i, path) in catalog.paths().iter().enumerate() {
                        if i % 128 == 0 && cancelled() {
                            return Err("Cancelled");
                        }
                        if catalog.matches_path(path, &query) {
                            matches.push(i);
                        }
                    }
                    self.query = query;
                    self.matches = Arc::new(matches);
                    self.catalog = Some(Arc::new(catalog));
                    self.advance("paths");
                } else if query != self.query {
                    return Err(STALE);
                }
                let catalog = self.catalog.as_ref().ok_or(STALE)?;
                let total = self.matches.len();
                if offset > total {
                    return Err("Invalid archive offset");
                }
                let rows = self.matches.iter().skip(offset).take(limit).map(|&i| {
                    let path = &catalog.paths()[i];
                    json!({"path":path,"renamedTo":catalog.renamed_to(path)})
                });
                let (items, next) = record_page(a, offset, total, rows)?;
                json!({"items":items,"total":total,"nextOffset":next,"skipped":catalog.skipped()})
            }
            Some("versions") => {
                check_parameters(a, &["offset", "limit", "itemOffset"])?;
                let path = a["path"].as_str().ok_or("Supply exact archive path")?;
                if self.path.is_none() {
                    if !start {
                        return Err(STALE);
                    }
                    if let Some(catalog) = &self.catalog {
                        let i = catalog
                            .paths()
                            .binary_search_by(|p| p.as_str().cmp(path))
                            .map_err(|_| STALE)?;
                        if self.matches.binary_search(&i).is_err() {
                            return Err(STALE);
                        }
                    }
                    let list = v
                        .recovery_listing(path, self.catalog.as_deref(), &cancelled)
                        .map_err(|_| "Cannot list this archive path")?;
                    self.path = Some(path.to_owned());
                    self.skipped = list.skipped;
                    self.versions = Arc::new(list.entries);
                    self.advance("versions");
                } else if self.path.as_deref() != Some(path) {
                    return Err(STALE);
                } else if self.preview.take().is_some() {
                    self.advance("versions");
                }
                let total = self.versions.len();
                if offset > total {
                    return Err("Invalid version offset");
                }
                let rows = self.versions.iter().enumerate().skip(offset).take(limit)
                    .map(|(index,item)| json!({"index":index,"kind":item.kind(),"interrupted":item.interrupted(),"modified":item.timestamp(),"label":item.label(),"path":item.path()}));
                let (items, next) = record_page(a, offset, total, rows)?;
                json!({"items":items,"total":total,"nextOffset":next,"skipped":self.skipped,"path":path,
                    "renamedTo":self.catalog.as_ref().and_then(|c| c.renamed_to(path))})
            }
            Some("preview") => {
                check_parameters(a, &["index", "offset", "itemOffset"])?;
                let path = self.path.as_deref().ok_or(STALE)?.to_owned();
                if a["path"] != path {
                    return Err(STALE);
                }
                let index = a["index"].as_u64().ok_or("Supply version index")? as usize;
                if self.preview.is_none() {
                    if !start {
                        return Err(STALE);
                    }
                    let item = self.versions.get(index).ok_or("Invalid version index")?;
                    if item.path() != path {
                        return Err(STALE);
                    }
                    let preview = v
                        .preview_recovery(item)
                        .map_err(|_| "Version changed or unavailable. Refresh versions")?;
                    self.preview = Some((index, Arc::new(preview)));
                    self.advance("preview");
                }
                let (selected, p) = self.preview.as_ref().ok_or(STALE)?;
                if *selected != index {
                    return Err(STALE);
                }
                // A fixed byte page keeps long Unicode notes cheap to seek.
                let total = p.text.len().div_ceil(8192).max(1);
                if offset >= total {
                    return Err("Invalid preview page");
                }
                let from = p.text.floor_char_boundary(offset * 8192);
                let to = p.text.floor_char_boundary((offset + 1) * 8192);
                let (items, next) = record_page(
                    a,
                    offset,
                    total,
                    std::iter::once(json!({"text":&p.text[from..to]})),
                )?;
                json!({"path":path,"index":index,"items":items,"total":total,"nextOffset":next,
                    "interrupted":self.versions.get(index).is_some_and(|item| item.interrupted()),
                    "attachment":p.attachment(),"canRestoreAttachment":p.can_restore_attachment(),"originalFolder":p.original_folder(),"folder":p.folder_path().unwrap_or("")})
            }
            _ => return Err("Unknown archive operation"),
        };
        reply["token"] = json!(self.token);
        reply["operation"] = a["operation"].clone();
        Ok(reply)
    }

    pub(super) fn control(
        &mut self,
        d: &mut Desk,
        a: &Value,
        history: &mut recovery_panel::RecoverySession,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let (index, preview) = self.preview.as_ref().ok_or(STALE)?;
        if !self.session.ptr_eq(&Arc::downgrade(&d.vault_session))
            || a["token"] != self.token
            || a["path"].as_str() != self.path.as_deref()
            || a["index"].as_u64() != Some(*index as u64)
        {
            return Err(STALE);
        }
        use crate::recovery_panel::ArchiveTarget;
        if a["operation"] != "restoreCopyAs" && a.get("destination").is_some() {
            return Err("Only restoreCopyAs accepts a destination");
        }
        match a["operation"].as_str() {
            Some("copy") if a.get("reviewed").is_none() => {
                cx.write_to_clipboard(ClipboardItem::new_string(preview.text.clone()));
                Ok(json!({"copied":true}))
            }
            Some(op @ ("restoreCopy" | "restoreAttachment" | "restoreCopyAs"))
                if a["reviewed"] == true =>
            {
                let target = match op {
                    "restoreAttachment" if preview.can_restore_attachment() => {
                        ArchiveTarget::OriginalAttachment
                    }
                    "restoreAttachment" => return Err("Original attachment path unavailable"),
                    "restoreCopyAs" => {
                        let path = a["destination"]
                            .as_str()
                            .ok_or("Pass the reviewed destination")?;
                        d.v.validate_preview_copy(preview, path).map_err(
                            |_| "Use an unused vault-relative path with the original extension",
                        )?;
                        ArchiveTarget::Exact(path.to_owned())
                    }
                    _ => ArchiveTarget::Numbered,
                };
                if d.mcp_dialog_open() || d.jump_busy(cx) {
                    return Err("Finish current operation first");
                }
                let mut result =
                    history.archive_restore(d, preview.clone(), target, &self.token, cx)?;
                self.preview = None;
                self.advance("versions");
                result["versionsToken"] = json!(self.token);
                Ok(result)
            }
            _ => Err(
                "Use copy, restoreCopy, restoreCopyAs or restoreAttachment after reviewing the preview",
            ),
        }
    }
}
