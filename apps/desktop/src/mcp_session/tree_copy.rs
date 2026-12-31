use super::*;
use crate::tree_menu::TreeCopy;
use sha2::{Digest, Sha256};

impl Desk {
    // All callers resolve visible rows in explorer order and verify the tree token first.
    pub(crate) fn mcp_tree_copy(
        &mut self,
        files: &[&str],
        preview: bool,
        a: &Value,
        cx: &mut Context<Self>,
    ) -> Reply {
        let format = TreeCopy::parse(a["format"].as_str(), self.workspace.links.markdown)?;
        if files.is_empty() {
            return Err("Choose a visible file or folder");
        }
        let single;
        let entries = if a["selection"] != true && format == TreeCopy::Path {
            single = [files[0].trim_end_matches('/')];
            &single[..]
        } else {
            files
        };
        let result = self.tree_copy_text(entries, format);
        let mut response = json!({"count":entries.len(),"format":a["format"]});
        if preview || a.get("copyToken").is_some() {
            let text = result
                .as_ref()
                .map_err(|_| "Cannot copy the entire selection in that format")?;
            let mut hash = Sha256::new();
            hash.update(
                json!([
                    a["token"],
                    a["view"],
                    a["selection"] == true,
                    a["path"],
                    a["format"],
                    entries.len()
                ])
                .to_string(),
            );
            hash.update(text.as_bytes());
            let token = hex_bytes(&hash.finalize());
            let offset = a["offset"].as_u64().unwrap_or_default() as usize;
            if (offset > 0 || a.get("copyToken").is_some()) && a["copyToken"] != token {
                return Err(
                    "Copy result changed. Request desktop_tree_copy_preview from offset zero",
                );
            }
            if preview {
                response["copyToken"] = json!(token);
                response["state"] = json!("preview");
                // Do not export the local vault root to the client.
                if format == TreeCopy::Absolute {
                    if offset != 0 {
                        return Err("Absolute paths have no text pages");
                    }
                    response["redacted"] = json!(true);
                    return Ok(response);
                }
                let mut chars = text.chars();
                if offset > 0 && chars.nth(offset - 1).is_none() {
                    return Err("Offset exceeds preview length");
                }
                let page: String = chars.by_ref().take(8192).collect();
                response["nextOffset"] = json!(chars.next().map(|_| offset + 8192));
                response["text"] = Value::String(page);
                return Ok(response);
            }
        }
        if self.finish_tree_copy(result, format, entries.len(), cx) {
            Ok(json!({"state":"copied","count":entries.len()}))
        } else if a.get("view").is_some() {
            Err("Could not copy selection in this format")
        } else {
            Ok(json!({"state":"error","error":self.status}))
        }
    }
}
