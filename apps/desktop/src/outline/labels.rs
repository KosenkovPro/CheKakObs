use super::*;
use std::ops::Range;

// The outline filter matches literal substrings of the entire lowercased
// heading. Preserve contextual casing and map expansions back to whole chars.
pub(super) fn ranges(title: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let lower = title.to_lowercase();
    let mut hits = lower.match_indices(query).peekable();
    let mut lowered = lower.char_indices();
    let mut marks: Vec<Range<usize>> = Vec::new();
    for (start, ch) in title.char_indices() {
        if hits.peek().is_none() {
            break;
        }
        let mut matched = false;
        for _ in ch.to_lowercase() {
            let Some((at, _)) = lowered.next() else { break };
            if hits.peek().is_some_and(|(i, _)| at >= i + query.len()) {
                hits.next();
            }
            matched |= hits.peek().is_some_and(|(i, _)| at >= *i);
        }
        if matched {
            let end = start + ch.len_utf8();
            if let Some(last) = marks.last_mut().filter(|r| r.end == start) {
                last.end = end;
            } else {
                marks.push(start..end);
            }
        }
    }
    marks
}

impl Desk {
    pub(crate) fn outline_title(&self, title: &str, query: &str) -> StyledText {
        if query.is_empty() {
            return StyledText::new(title.to_owned());
        }
        picker::QuickLabel::paint_fields(
            title,
            "",
            &ranges(title, query),
            &[],
            self.appearance.light,
        )
        .0
    }

    pub(crate) fn outline_arrow(
        &self,
        id: impl Into<ElementId>,
        title: &str,
        folded: bool,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let (icon, action) = if folded {
            (Icon::ChevronRight, lang.text("Развернуть", "Expand"))
        } else {
            (Icon::ChevronDown, lang.text("Свернуть", "Collapse"))
        };
        let hover = self.chrome_hover();
        let hint = lang.text(
            "Shift+щелчок — со всеми подразделами",
            "Shift+click to include all subsections",
        );
        let tip = format!("{action} · {hint}");
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(format!("{action} {title}"))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.))
            .rounded_sm()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child(self.glyph(icon, 14.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
    }

    pub(crate) fn outline_fold_all(&self, id: &'static str, collapse: bool) -> Stateful<Div> {
        let lang = self.appearance.language;
        let (icon, label) = if collapse {
            (Icon::FoldFolders, lang.text("Свернуть всё", "Collapse all"))
        } else {
            (
                Icon::UnfoldFolders,
                lang.text("Развернуть всё", "Expand all"),
            )
        };
        let hover = self.chrome_hover();
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded_md()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child(self.glyph(icon, 16.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
    }
}
