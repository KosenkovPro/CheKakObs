use super::*;
use gpui_component::input::TabSize;

/// Only display settings are shared. Mirrors keep independent selection and scroll state.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct EditorDisplay {
    numbers: bool,
    guides: bool,
    whitespace: bool,
    margin: Option<usize>,
    trailing_rows: Option<usize>,
    indent: u8,
    hard_tabs: bool,
    wrap: bool,
}

impl From<&vault::Workspace> for EditorDisplay {
    fn from(p: &vault::Workspace) -> Self {
        Self {
            numbers: p.numbers,
            guides: p.show_indent_guides(),
            whitespace: p.show_whitespace,
            margin: p.cursor_margin.map(usize::from),
            trailing_rows: (!p.allow_scroll_past_end()).then_some(0),
            indent: p.indent,
            hard_tabs: p.hard_tabs,
            wrap: p.wrap,
        }
    }
}

impl EditorDisplay {
    fn tab_size(self) -> TabSize {
        TabSize {
            tab_size: self.indent as usize,
            hard_tabs: self.hard_tabs,
        }
    }

    pub(crate) fn build(self, w: &mut Window, cx: &mut Context<EditorState>) -> EditorState {
        EditorState::new(w, cx)
            .language("markdown")
            .line_number(self.numbers)
            .indent_guides(self.guides)
            .note_fold_width(crate::reading::colors::fold_column)
            .note_colors(crate::reading::colors::editor_color)
            .active_line_only_when_focused(true)
            .guide_color(crate::reading::colors::guide_color)
            .show_whitespaces(self.whitespace)
            .cursor_surrounding_lines(self.margin)
            .scroll_beyond_last_line(self.trailing_rows)
            .tab_size(self.tab_size())
            .soft_wrap(self.wrap)
            .searchable(true)
            .search_replacement_plan(vault::proposal::replace_hits)
            .search_body_start(|text| vault::note_body_start_chars(text.chars()))
    }

    pub(crate) fn update(
        self,
        old: Self,
        e: &mut EditorState,
        w: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        if self.numbers != old.numbers {
            e.set_line_number(self.numbers, w, cx);
        }
        if self.guides != old.guides {
            e.set_indent_guides(self.guides, w, cx);
        }
        if self.whitespace != old.whitespace {
            e.set_show_whitespaces(self.whitespace, w, cx);
        }
        if self.trailing_rows != old.trailing_rows {
            e.set_scroll_beyond_last_line(self.trailing_rows, w, cx);
        }
        if self.margin != old.margin {
            e.set_cursor_surrounding_lines(self.margin, w, cx);
        }
        if self.indent != old.indent || self.hard_tabs != old.hard_tabs {
            e.set_tab_size(self.tab_size(), cx);
        }
        if self.wrap != old.wrap {
            e.set_soft_wrap(self.wrap, w, cx);
        }
    }
}
