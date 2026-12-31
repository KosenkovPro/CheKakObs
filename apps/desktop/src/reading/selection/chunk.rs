use super::*;

impl Selection {
    pub(super) fn text_chunk(
        &self,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        args: &serde_json::Value,
        offset: usize,
        token: String,
    ) -> chekakobs_mcp::Reply {
        if args.get("itemOffset").is_some() || args.get("limit").is_some() {
            return Err("Use only a byte offset and optional chunkBytes for selectedText");
        }
        let max = match args.get("chunkBytes") {
            None => 8192,
            Some(n) => n
                .as_u64()
                .filter(|v| (4..=49152).contains(v))
                .ok_or("Expected chunkBytes between 4 and 49152")? as usize,
        };
        let mut text = String::new();
        let mut total = 0usize;
        let mut full = false;
        let mut invalid = false;
        // Leave room for metadata in the 64 KiB response, even for
        // control characters that need six-byte JSON escape sequences.
        let mut budget = 49152usize;
        self.visit_text(page, rows, hidden, |part| {
            let start = total;
            total = total.checked_add(part.len())?;
            if full || total <= offset {
                return Some(());
            }
            let Some(tail) = part.get(offset.saturating_sub(start)..) else {
                invalid = true;
                return None;
            };
            let mut end = 0;
            for c in tail.chars() {
                let cost = match c {
                    '"' | '\\' => 2,
                    '\0'..='\u{1f}' => 6,
                    _ => c.len_utf8(),
                };
                if text.len() + end + c.len_utf8() > max || cost > budget {
                    full = true;
                    break;
                }
                end += c.len_utf8();
                budget -= cost;
            }
            text.push_str(&tail[..end]);
            Some(())
        })
        .ok_or({
            if invalid {
                "Expected a UTF-8 byte boundary within the selection"
            } else {
                "Select visible text first"
            }
        })?;
        if total == 0 {
            return Err("Select visible text first");
        }
        if offset > total {
            return Err("Offset exceeds selected text length");
        }
        let end = offset + text.len();
        Ok(serde_json::json!({"token":token,"text":text,
            "format":if self.rectangle(page).is_some() {"tsv"} else {"text"},
            "offset":offset,"totalBytes":total,"nextOffset":(end<total).then_some(end)}))
    }
}
