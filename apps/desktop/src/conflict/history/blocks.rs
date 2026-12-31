use super::*;
use serde_json::{Value, json};

pub(super) const SIZE: usize = 25;

#[derive(Default)]
pub(super) struct Entry {
    first: usize,
    left: Option<usize>,
    right: Option<usize>,
    removed: usize,
    added: usize,
}

pub(super) fn index(
    diff: &Comparison,
    count: usize,
    cancelled: impl Fn() -> bool,
) -> Option<Vec<Entry>> {
    let mut entries: Vec<Entry> = Vec::with_capacity(count);
    for (row, line) in diff.lines.iter().enumerate() {
        if row % 1024 == 0 && cancelled() {
            return None;
        }
        let Some(i) = line.block else { continue };
        if i == entries.len() {
            entries.push(Entry {
                first: row,
                ..Default::default()
            });
        }
        let entry = entries.get_mut(i)?;
        entry.left = entry.left.or(line.left);
        entry.right = entry.right.or(line.right);
        entry.removed += usize::from(line.left.is_some());
        entry.added += usize::from(line.right.is_some());
    }
    Some(entries)
}

impl Loaded {
    fn block_range(&self, page: usize) -> std::ops::Range<usize> {
        let from = page * SIZE;
        from..(from + SIZE).min(self.blocks.len())
    }

    fn summary(&self, i: usize) -> (Option<usize>, Option<usize>, String) {
        let e = &self.blocks[i];
        let mut chars = self.diff.lines[e.first].text.chars();
        let mut excerpt: String = chars
            .by_ref()
            .take(64)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        if chars.next().is_some() {
            excerpt.push('…')
        }
        (e.left, e.right, excerpt)
    }

    pub(crate) fn block_labels(&self, cursor: &Cursor) -> Vec<(usize, String)> {
        self.block_range(cursor.page)
            .map(|i| {
                let e = &self.blocks[i];
                let (left, right, excerpt) = self.summary(i);
                let number = |n: Option<usize>| n.map_or_else(|| "–".to_owned(), |n| n.to_string());
                let mark = if cursor.selected == Some(i) {
                    "✓ "
                } else {
                    ""
                };
                (
                    i,
                    format!(
                        "{mark}#{}  {} → {}  −{} +{}  {excerpt}",
                        i + 1,
                        number(left),
                        number(right),
                        e.removed,
                        e.added
                    ),
                )
            })
            .collect()
    }

    pub(crate) fn block_arg(&self, a: &Value) -> Result<usize, &'static str> {
        if !a.as_object().is_some_and(|obj| {
            obj.keys()
                .all(|k| matches!(k.as_str(), "token" | "operation" | "view" | "block"))
        }) {
            return Err("Unexpected selectBlock argument");
        }
        a["block"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .and_then(|n| n.checked_sub(1))
            .filter(|&i| i < self.blocks.len())
            .ok_or("Expected a one-based block within blockCount")
    }

    pub(super) fn describe_blocks(
        &self,
        cursor: &Cursor,
        a: &Value,
        out: &mut Value,
    ) -> Result<(), &'static str> {
        let range = self.block_range(cursor.page);
        let total = range.len();
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if offset > total {
            return Err("Offset exceeds change list page length");
        }
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let rows=range.skip(offset).take(limit).map(|i|{
            let e=&self.blocks[i];
            let (left,right,excerpt)=self.summary(i);
            json!({"block":i+1,"left":left,"right":right,"removed":e.removed,"added":e.added,
                "excerpt":excerpt,"diffPage":self.anchors[i].page,"diffOffset":self.anchors[i].fragment})
        });
        let (items, next) = crate::mcp_session::record_page(a, offset, total, rows)?;
        out["blockCount"] = json!(self.blocks.len());
        out["selectedBlock"] = json!(cursor.selected.map(|i| i + 1));
        out["items"] = json!(items);
        out["total"] = json!(total);
        out["nextOffset"] = json!(next);
        Ok(())
    }
}
