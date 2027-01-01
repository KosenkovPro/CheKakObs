//! Session-local file recovery browser. Archive searches and preview reads
//! run on a worker; no vault file is opened for writing by a read request.
use super::*;
use vault::{RecoveryCatalog, RecoveryPreview, RecoveryVersion};

const STALE: &str = "Archive snapshot expired. Start a new paths or versions request";
#[derive(Clone)]
enum Comparison {
    Earlier(usize),
    Disk(String),
}

#[derive(Default, Clone)]
pub(super) struct Browser {
    session: std::sync::Weak<()>,
    generation: u64,
    token: String,
    catalog: Option<Arc<RecoveryCatalog>>,
    query: String,
    current_path: Option<String>,
    matches: Arc<Vec<usize>>,
    path: Option<String>,
    versions: Arc<Vec<RecoveryVersion>>,
    skipped: usize,
    preview: Option<(usize, Arc<RecoveryPreview>)>,
    changes: Option<(Comparison, Arc<vault::RecoveryChanges>)>,
    fields_read: usize,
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
            if !start
                || matches!(
                    a["operation"].as_str(),
                    Some("preview" | "changes" | "diskChanges" | "canvasFields" | "baseFields")
                )
            {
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
                check_parameters(
                    a,
                    &["query", "currentPath", "offset", "limit", "itemOffset"],
                )?;
                let current = match a.get("currentPath") {
                    None => None,
                    Some(Value::String(path)) if !path.is_empty() && a.get("query").is_none() => {
                        Some(path.as_str())
                    }
                    _ => return Err("Supply currentPath alone or use query"),
                };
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
                        if current.map_or_else(
                            || catalog.matches_path(path, &query),
                            |target| catalog.matches_current_path(path, target),
                        ) {
                            matches.push(i);
                        }
                    }
                    self.current_path = current.map(str::to_owned);
                    self.query = query;
                    self.matches = Arc::new(matches);
                    self.catalog = Some(Arc::new(catalog));
                    self.advance("paths");
                } else if query != self.query || current != self.current_path.as_deref() {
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
                    self.changes = None;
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
            Some(operation @ ("canvasFields" | "baseFields")) => {
                check_parameters(a, &["index", "offset"])?;
                let (index, preview) = self.preview.clone().ok_or(STALE)?;
                if self.changes.is_some()
                    || a["index"].as_u64() != Some(index as u64)
                    || a["path"].as_str() != self.path.as_deref()
                {
                    return Err(STALE);
                }
                if preview.is_base_snapshot() != (operation == "baseFields") {
                    return Err("Choose the field operation matching the snapshot type");
                }
                let fields = preview
                    .structured_fields()
                    .ok_or("Select a Canvas or Bases snapshot first")?;
                let total = fields.len().div_ceil(8192).max(1);
                if offset > self.fields_read || offset >= total {
                    return Err("Read document field pages in order");
                }
                let start = fields.floor_char_boundary(offset * 8192);
                let end = fields.floor_char_boundary((offset + 1) * 8192);
                self.fields_read = self.fields_read.max(offset + 1);
                self.advance(operation);
                json!({"path":self.path,"index":index,"total":total,"items":[{"text":&fields[start..end]}],
                    "nextOffset":(offset+1<total).then_some(offset+1),"reviewReady":self.fields_read==total})
            }
            Some(operation @ ("changes" | "diskChanges")) => {
                let disk = operation == "diskChanges";
                check_parameters(a, &["index", "offset", "itemOffset"])?;
                let (index, preview) = self.preview.clone().ok_or(STALE)?;
                if a["index"].as_u64() != Some(index as u64)
                    || a["path"].as_str() != self.path.as_deref()
                {
                    return Err(STALE);
                }
                if self.changes.is_none() {
                    if !start {
                        return Err(STALE);
                    }
                    let (target, changes) = if disk {
                        let (changes, revision) = v.recovery_disk_changes(&preview)
                            .map_err(|_| "Cannot compare the original disk path. Refresh versions and check the 100000 line limit")?;
                        (Comparison::Disk(revision), changes)
                    } else {
                        let previous = RecoveryVersion::previous_snapshot(&self.versions, index)
                            .ok_or("No earlier snapshot available")?;
                        let changes = v.recovery_changes(&preview, &self.versions[previous])
                            .map_err(|_| "Cannot compare snapshots. Refresh versions and check the 100000 line limit")?;
                        (Comparison::Earlier(previous), changes)
                    };
                    self.changes = Some((target, Arc::new(changes)));
                    self.advance(operation);
                }
                let (target, changes) = self.changes.as_ref().ok_or(STALE)?;
                let (previous, revision) = match target {
                    Comparison::Earlier(i) if !disk => (Some(*i), None),
                    Comparison::Disk(revision) if disk => (None, Some(revision)),
                    _ => return Err(STALE),
                };
                let total = changes.text.len().div_ceil(8192).max(1);
                if offset >= total {
                    return Err("Invalid changes page");
                }
                let from = changes.text.floor_char_boundary(offset * 8192);
                let to = changes.text.floor_char_boundary((offset + 1) * 8192);
                let (items, next) = record_page(
                    a,
                    offset,
                    total,
                    std::iter::once(json!({"text":&changes.text[from..to]})),
                )?;
                json!({"path":self.path,"index":index,"previousIndex":previous,"diskRevision":revision,"added":changes.added,
                       "removed":changes.removed,"items":items,"total":total,"nextOffset":next})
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
                    self.fields_read = 0;
                    self.preview = Some((index, Arc::new(preview)));
                    self.advance("preview");
                }
                if self.changes.is_some() {
                    if !start || self.preview.as_ref().is_none_or(|(i, _)| *i != index) {
                        return Err(STALE);
                    }
                    self.changes = None;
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
                    "canvas":p.canvas_fields().is_some(),"base":p.is_base_snapshot(),"fieldPages":p.structured_fields().map(|f| f.len().div_ceil(8192).max(1)),
                    "previousIndex":RecoveryVersion::previous_snapshot(&self.versions,index),
                    "canCompareDisk":v.can_compare_recovery_disk(p),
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
        if self.changes.is_some() {
            return Err("Read the full preview again before copying or restoring");
        }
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
                let target = if let Some(fields) = preview.structured_fields() {
                    if self.fields_read != fields.len().div_ceil(8192).max(1) {
                        return Err(
                            "Read all field pages for this snapshot and confirm review first",
                        );
                    }
                    match target {
                        ArchiveTarget::Exact(path) => ArchiveTarget::ReviewedDocument(Some(path)),
                        ArchiveTarget::Numbered => ArchiveTarget::ReviewedDocument(None),
                        _ => return Err(STALE),
                    }
                } else {
                    target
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bases_review_requires_its_own_pages_in_order() {
        let root = tempfile::tempdir().unwrap();
        let path = "Список.base";
        let mut raw = String::from("views:\n  - type: table\n    name: Before\n");
        for i in 0..400 {
            raw.push_str(&format!("поле_будущего_{i}: true\n"));
        }
        std::fs::write(root.path().join(path), raw).unwrap();
        let v = Vault::open(root.path()).unwrap();
        let doc = v.base(path, 0, || false).unwrap();
        let plan = v.plan_base_rename(path, &doc, "After").unwrap();
        v.apply_base_rename(&plan, true).unwrap();
        let session = Arc::new(());
        let mut browser = Browser::default();
        let mut read = |args: Value| browser.read(&v, &session, &args, || false);
        let versions = read(json!({"operation":"versions","path":path})).unwrap();
        let mut page = read(json!({"operation":"preview","path":path,"index":0,
            "token":versions["token"]}))
        .unwrap();
        assert_eq!(page["base"], true);
        assert_eq!(page["canvas"], false);
        let pages = page["fieldPages"].as_u64().unwrap();
        assert!(pages > 1);
        for (operation, offset) in [("canvasFields", 0), ("baseFields", 1)] {
            assert!(
                read(json!({"operation":operation,"offset":offset,"path":path,
                "index":0,"token":page["token"]}))
                .is_err()
            );
        }
        for offset in 0..pages {
            page = read(json!({"operation":"baseFields","offset":offset,"path":path,
                "index":0,"token":page["token"]}))
            .unwrap();
            assert_eq!(page["reviewReady"], offset + 1 == pages);
        }
    }

    #[test]
    fn disk_comparison_keeps_one_revision_until_return_to_preview() {
        let root = tempfile::tempdir().unwrap();
        let path = "Пример.md";
        let file = root.path().join(path);
        std::fs::write(&file, "old\n").unwrap();
        let v = Vault::open(root.path()).unwrap();
        let live = format!("{}marker\n", "я".repeat(5000));
        let revision = v.save(path, &v.read(path).unwrap().rev, &live).unwrap();
        let session = Arc::new(());
        let mut browser = Browser::default();
        let mut read = |args: Value| browser.read(&v, &session, &args, || false);
        let versions = read(json!({"operation":"versions","path":path})).unwrap();
        let preview =
            read(json!({"operation":"preview","path":path,"index":0,"token":versions["token"]}))
                .unwrap();
        assert_eq!(preview["canCompareDisk"], true);
        let args =
            json!({"operation":"diskChanges","path":path,"index":0,"token":preview["token"]});
        let first = read(args.clone()).unwrap();
        assert_eq!(first["diskRevision"], revision);
        assert_eq!(first["nextOffset"], 1);
        assert!(read(args).is_err());
        std::fs::write(&file, "updated\n").unwrap();
        assert!(
            read(json!({"operation":"changes","path":path,"index":0,"token":first["token"]}))
                .is_err()
        );
        let second = read(json!({"operation":"diskChanges","path":path,"index":0,"token":first["token"],"offset":1})).unwrap();
        assert_eq!(second["diskRevision"], revision);
        assert!(
            second["items"][0]["text"]
                .as_str()
                .unwrap()
                .contains("marker")
        );
        let full =
            read(json!({"operation":"preview","path":path,"index":0,"token":second["token"]}))
                .unwrap();
        let latest =
            read(json!({"operation":"diskChanges","path":path,"index":0,"token":full["token"]}))
                .unwrap();
        assert_ne!(latest["diskRevision"], revision);
        assert_eq!(latest["items"][0]["text"], "- old\n+ updated\n");
    }
}
