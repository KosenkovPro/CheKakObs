use super::*;

impl View {
    pub(super) fn page_step(&self, style: crate::tree_style::Style) -> usize {
        ((self.scroll.bounds().size.height / px(style.row_height.max(1.))) as usize)
            .saturating_sub(1)
            .clamp(1, 150)
    }

    pub(super) fn navigate(&self, direction: &str, step: usize) -> Option<Tool> {
        let last = self.rows.len().min(self.limit).checked_sub(1)?;
        let at = self.cursor.unwrap_or(0).min(last);
        let row = &self.rows[at];
        let i = match direction {
            "first" => 0,
            "last" => last,
            "up" => at.saturating_sub(1),
            "down" if self.cursor.is_none() => 0,
            "down" => (at + 1).min(self.rows.len() - 1),
            "pageUp" => at.saturating_sub(step),
            "pageDown" => (at + step).min(self.rows.len() - 1),
            "left" | "right" if self.cursor.is_none() => 0,
            "left" if row.branch && !self.collapsed.contains(&row.key) => {
                return Some(Tool::Branch(row.key.clone()));
            }
            "left" => self.rows[..at]
                .iter()
                .rposition(|r| r.depth < row.depth)
                .unwrap_or(at),
            "right" if row.branch && self.collapsed.contains(&row.key) => {
                return Some(Tool::Branch(row.key.clone()));
            }
            "right" if self.rows.get(at + 1).is_some_and(|r| r.depth > row.depth) => at + 1,
            "right" => at,
            _ => return None,
        };
        Some(Tool::Select(Some(i)))
    }
}
