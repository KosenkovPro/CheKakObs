use super::*;
use std::ops::Range;

pub(super) fn ranges(title: &str, query: &str) -> Vec<Range<usize>> {
    heading_ranges(title, query, false)
}

// Match against the same key as the resolver, then map hits to the original
// graphemes. In particular a composed accent can occupy several source bytes.
// Lowercase the whole string to retain contextual forms such as final sigma.
pub(crate) fn heading_ranges(title: &str, query: &str, fuzzy: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return vec![];
    }
    let fold = |s: &str| {
        let key = vault::heading_key(s);
        if fuzzy { key.replace('ё', "е") } else { key }
    };
    let lower = fold(title);
    let query = fold(query);
    let mut hits = lower
        .match_indices(query.as_str())
        .map(|(i, _)| i..i + query.len());
    if !fuzzy {
        return vault::quick::source_spans(title, 0, hits);
    }
    if let Some(first) = hits.next() {
        return vault::quick::source_spans(title, 0, [first]);
    }
    let mut chars = lower.char_indices();
    let mut marks = Vec::new();
    for wanted in query.chars().filter(|ch| !ch.is_whitespace()) {
        let Some((at, ch)) = chars.find(|(_, ch)| *ch == wanted) else {
            return vec![];
        };
        marks.push(at..at + ch.len_utf8());
    }
    vault::quick::source_spans(title, 0, marks)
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
