use super::*;

pub(crate) struct Selection {
    pub query: String,
    pub token: String,
    pub count: usize,
}

pub(crate) fn selected_query(
    editor: &Entity<EditorState>,
    literal: bool,
    cx: &App,
) -> Option<Selection> {
    let field = editor.read(cx);
    if field.is_composing() || field.selection_summary().0 > 4096 {
        return None;
    }
    let mut ranges: Vec<_> = field
        .selections()
        .into_iter()
        .map(|(range, _)| range)
        .filter(|r| !r.is_empty())
        .collect();
    ranges.sort_by_key(|r| r.start);
    let mut parts = Vec::new();
    let mut remaining = 4096usize;
    for range in &ranges {
        remaining = remaining.checked_sub(range.len())?;
        parts.push(field.committed_text().slice(range.clone()).to_string());
    }
    let query = vault::selected_query(&parts, literal)?;
    let token =
        crate::mcp_session::digest_hex(&format!("{:?}:{:?}:{}", editor.entity_id(), ranges, query));
    Some(Selection {
        query,
        token,
        count: parts.len(),
    })
}
