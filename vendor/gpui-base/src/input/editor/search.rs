use crate::input::InputModeKind;
use aho_corasick::AhoCorasick;
use gpui::{Context, Window};
use ropey::Rope;
use std::{ops::Range, rc::Rc};

use super::{
    InputBaseState, Replace, RopeExt as _, Search, movement::MoveDirection, state::ScrollPadding,
};

#[path = "search/selection_scope.rs"]
mod selection_scope;

/// Summary of an exact edit. The replacement text is never retained.
pub struct ReplacementPreview {
    pub matched: usize,
    pub changed: usize,
    pub lines: std::ops::RangeInclusive<usize>,
    pub span: Range<usize>,
    pub before_bytes: usize,
    pub after_bytes: usize,
}

/// Stateful, presentation-independent search engine used by text inputs.
#[derive(Debug, Clone)]
pub struct SearchMatcher {
    text: Rope,
    pub query: Option<AhoCorasick>,
    unicode_query: Option<regex::Regex>,
    matched_ranges: Rc<Vec<Range<usize>>>,
    current_match_ix: usize,
    replacing: bool,
    whole_word: bool,
    scope: Option<Vec<Range<usize>>>,
    body_only: bool,
    replacement_error: Option<String>,
}

/// One search over an input: the query, how the built-in panel shows it, and
/// its matches. Read it through [`InputBaseState::search_session`]; it is
/// written only through the input state's search methods, and it grows, so
/// build it with `Default` and do not destructure it exhaustively.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SearchSession {
    /// The built-in search panel is showing.
    pub open: bool,
    pub replace_mode: bool,
    pub case_insensitive: bool,
    pub query: String,
    pub replacement: String,
    pub anchor_offset: Option<usize>,
    pub matcher: SearchMatcher,
    body_start: Option<fn(&Rope) -> Option<usize>>,
    // One persistent rope snapshot per scoped session, shared with the panel.
    // Unknown edits must not cause guessed offsets to become writable.
    previous_scope: Option<Rc<(Rope, Vec<Range<usize>>)>>,
    /// A search is in progress and its matches are highlighted: the panel is
    /// open, or a query was set without it and not closed since.
    active: bool,
}

impl Default for SearchSession {
    fn default() -> Self {
        Self {
            open: false,
            active: false,
            replace_mode: false,
            case_insensitive: true,
            query: String::new(),
            replacement: String::new(),
            anchor_offset: None,
            matcher: SearchMatcher::new(),
            body_start: None,
            previous_scope: None,
        }
    }
}

impl SearchSession {
    pub fn selection_restore_pending(&self) -> bool {
        self.previous_scope.is_some()
            && !self.matcher.body_only()
            && self.matcher.selection_scope().is_some_and(|s| s.is_empty())
    }

    pub fn can_toggle_body(&self) -> bool {
        self.body_start.is_some() && (self.matcher.scope.is_none() || self.matcher.body_only())
    }

    pub(crate) fn open(&mut self, replace_mode: bool, replaceable: bool) {
        self.open = true;
        self.active = true;
        self.replace_mode = replace_mode && replaceable;
    }

    /// Start a search without the built-in panel. A custom search UI drives
    /// the session through [`InputBaseState::set_search_query`], and the
    /// editor highlights the matches the same way it does for the panel.
    pub(crate) fn activate(&mut self) {
        self.active = true;
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.active = false;
    }

    /// Whether a search is in progress: the built-in panel is open, or a
    /// query was set without it and [`InputBaseState::close_search`] has not
    /// run since. Matches are highlighted while this holds.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Whether matches must be whole words. Set through the input state's
    /// [`InputBaseState::set_search_whole_word`] or the panel's toggle.
    pub fn is_whole_word(&self) -> bool {
        self.matcher.is_whole_word()
    }

    pub(crate) fn update_query(&mut self, query: impl Into<String>, case_insensitive: bool) {
        let query = query.into();
        if self.query == query && self.case_insensitive == case_insensitive {
            return;
        }

        self.query = query;
        self.case_insensitive = case_insensitive;
        self.matcher.update_query(&self.query, case_insensitive);
    }
}

impl<M: InputModeKind> InputBaseState<M> {
    /// Open the search session, or re-invoke it if it is already open.
    ///
    /// This is not idempotent: every call advances
    /// [`InputBaseState::search_activation_revision`], and the presentation
    /// layer answers that by re-focusing the search field and selecting its
    /// contents, the same as pressing the shortcut a second time. Call it from
    /// an action or another user gesture, never from a render pass or an
    /// observer that runs every frame — that would re-select the field under
    /// the user on every frame and make it impossible to type.
    pub fn open_search(&mut self, replace_mode: bool, cx: &mut Context<Self>) {
        if !self.searchable {
            return;
        }
        self.search_session.matcher.replacement_error = None;
        self.search_activation_revision = self.search_activation_revision.wrapping_add(1);
        self.search_session.previous_scope = None;
        let was_scoped = self.search_session.matcher.scope.take().is_some();
        self.search_session
            .open(replace_mode, self.is_replaceable());
        let selected = self.selected_text().to_string();
        let query = if selected.is_empty() {
            self.search_session.query.clone()
        } else {
            selected
        };
        let query_changed = query != self.search_session.query;
        // A retained query resumes its previous occurrence. Only a new query
        // is anchored to the current viewport.
        self.search_session.anchor_offset = if query_changed {
            self.last_layout
                .as_ref()
                .map(|layout| layout.visible_range_offset.start)
        } else {
            None
        };
        let case_insensitive = self.search_session.case_insensitive;
        let session = &mut self.search_session;
        if query_changed {
            session.matcher.text = self.text.clone();
            session.update_query(query, case_insensitive);
        } else if was_scoped {
            session.matcher.text = self.text.clone();
            session.matcher.update_matches();
        } else {
            session.matcher.update(&self.text);
        }
        if query_changed && let Some(anchor) = self.search_session.anchor_offset {
            self.search_session.matcher.update_cursor_by_offset(anchor);
        }
        cx.notify();
    }

    /// Resume an explicit literal search from another presentation without
    /// seeding it from the editor selection or enabling replacements.
    pub fn resume_literal_search(
        &mut self,
        query: String,
        case_insensitive: bool,
        whole_word: bool,
        body_only: bool,
        index: usize,
        source: Option<(usize, usize, usize)>,
        exact: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        if !self.searchable || self.is_composing() {
            return;
        }
        self.search_session.matcher.replacement_error = None;
        self.search_activation_revision = self.search_activation_revision.wrapping_add(1);
        self.search_session.previous_scope = None;
        let scope = body_only.then(|| self.search_body_ranges());
        let session = &mut self.search_session;
        let changed = session.matcher.scope != scope || session.matcher.whole_word != whole_word
            || session.matcher.text != self.text;
        session.matcher.text = self.text.clone();
        session.matcher.scope = scope;
        session.matcher.body_only = body_only;
        session.matcher.whole_word = whole_word;
        session.open(false, false);
        session.anchor_offset = None;
        if session.query != query || session.case_insensitive != case_insensitive {
            session.update_query(query, case_insensitive);
        } else if changed {
            session.matcher.update_matches();
        }
        let exact_index = exact.and_then(|range| {
            let hits = session.matcher.matched_ranges();
            let index = hits.partition_point(|hit| hit.start < range.start);
            (hits.get(index) == Some(&range)).then_some(index)
        });
        let selected = source.and_then(|(first, last, ordinal)| {
            let hits = session.matcher.matched_ranges();
            let line = |r: &Range<usize>| self.text.byte_to_line_idx(r.start, ropey::LineType::LF);
            let start = hits.partition_point(|r| line(r) < first);
            let end = hits.partition_point(|r| line(r) <= last);
            (start < end).then(|| start.saturating_add(ordinal).min(end - 1))
        });
        session.matcher.set_current_match_index(exact_index.or(selected).unwrap_or(index));
        self.reveal_current_search_match(cx);
        cx.notify();
    }

    pub fn search_session(&self) -> &SearchSession {
        &self.search_session
    }

    /// A counter that advances every time [`InputBaseState::open_search`] runs,
    /// including while the session is already open.
    ///
    /// Re-invoking search leaves the session itself identical, so a presentation
    /// layer that decides what to rebuild by comparing session state cannot see
    /// the second request. Fold this into that comparison to notice it.
    pub fn search_activation_revision(&self) -> u64 {
        self.search_activation_revision
    }

    #[doc(hidden)]
    pub fn set_search_replace_mode(&mut self, replace_mode: bool, cx: &mut Context<Self>) {
        self.search_session.replace_mode = replace_mode && self.is_replaceable();
        cx.notify();
    }

    /// Returns true if the search panel can replace the matches.
    ///
    /// This is false when the input is not `replaceable`, or when it is
    /// `disabled` or `readonly`.
    pub fn is_replaceable(&self) -> bool {
        self.replaceable && self.is_editable()
    }

    /// Set the search query and highlight its matches.
    ///
    /// This is the entry point for a custom search UI: it needs neither
    /// `searchable` nor the built-in panel. Navigate the matches with
    /// [`InputBaseState::next_search_match`] and
    /// [`InputBaseState::previous_search_match`], read the count and the
    /// current index from [`InputBaseState::search_session`], and end the
    /// search with [`InputBaseState::close_search`].
    ///
    /// A changed query or case mode starts at the current viewport. Setting
    /// the same query and case mode again retains the current occurrence.
    pub fn set_search_query(
        &mut self,
        query: impl Into<String>,
        case_insensitive: bool,
        cx: &mut Context<Self>,
    ) {
        self.set_search_options(
            query,
            case_insensitive,
            self.search_session.is_whole_word(),
            cx,
        );
    }

    /// Apply both filters before revealing a match. An intermediate query
    /// should never open an unrelated fold.
    pub fn set_search_options(
        &mut self,
        query: impl Into<String>,
        case_insensitive: bool,
        whole_word: bool,
        cx: &mut Context<Self>,
    ) {
        let query = query.into();
        let query_changed = query != self.search_session.query
            || case_insensitive != self.search_session.case_insensitive
            || whole_word != self.search_session.is_whole_word();
        self.search_session.anchor_offset = if query_changed {
            self.last_layout
                .as_ref()
                .map(|layout| layout.visible_range_offset.start)
        } else {
            None
        };
        self.search_session.activate();
        if query != self.search_session.query || case_insensitive != self.search_session.case_insensitive {
            // Updating the query already scans the text with the new options.
            self.search_session.matcher.whole_word = whole_word;
            self.search_session.update_query(query, case_insensitive);
        } else {
            self.search_session.matcher.set_whole_word(whole_word);
        }
        self.sync_search_matcher();
        if query_changed && let Some(anchor) = self.search_session.anchor_offset {
            self.search_session.matcher.update_cursor_by_offset(anchor);
        }
        if query_changed {
            self.reveal_current_search_match(cx);
        }
        cx.notify();
    }

    /// Require search matches to be whole words.
    ///
    /// A match is a whole word when the character immediately before it and
    /// the character immediately after it are not word characters
    /// (`char::is_alphanumeric()` or `_`). The bounds are evaluated on whole
    /// Unicode characters, so a match adjacent to an accented letter or a CJK
    /// character is not a whole word.
    ///
    /// The option is off by default and stays in effect across query and case
    /// changes, like [`InputBaseState::set_search_query`]'s case mode. The
    /// built-in search panel toggles it with
    /// [`InputBaseState::search_session`]'s current value, and a custom search
    /// UI can set it through this method.
    pub fn set_search_whole_word(&mut self, whole_word: bool, cx: &mut Context<Self>) {
        if self.search_session.is_whole_word() == whole_word {
            return;
        }
        self.search_session.anchor_offset = self
            .last_layout
            .as_ref()
            .map(|layout| layout.visible_range_offset.start);
        self.search_session.matcher.set_whole_word(whole_word);
        self.sync_search_matcher();
        if let Some(anchor) = self.search_session.anchor_offset {
            self.search_session.matcher.update_cursor_by_offset(anchor);
        }
        self.reveal_current_search_match(cx);
        cx.notify();
    }

    /// End the search: hide the built-in panel and the match highlights. The
    /// query is kept so the next [`InputBaseState::open_search`] resumes it.
    pub fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search_session.previous_scope = None;
        self.search_session.matcher.replacement_error = None;
        let matcher = &mut self.search_session.matcher;
        if matcher.scope.take().is_some() {
            // Discard the scoped results. Navigation and reopening both sync
            // against the live rope; closing must not scan the whole note.
            matcher.text = Rope::new();
            matcher.matched_ranges = Rc::new(Vec::new());
            matcher.current_match_ix = 0;
            matcher.body_only = false;
            matcher.replacing = false;
        }
        self.search_session.close();
        cx.notify();
    }

    /// CheKakObs: resume a search after an exact edit without reselecting
    /// matches created inside the replacement. Wrap after the final hit.
    pub fn reveal_search_from(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.sync_search_matcher();
        let matcher = &mut self.search_session.matcher;
        if matcher.is_empty() {
            return;
        }
        let ranges = matcher.matched_ranges();
        let next = ranges.partition_point(|r| r.start < offset) % ranges.len();
        matcher.set_current_match_index(next);
        self.reveal_current_search_match(cx);
        cx.notify();
    }

    /// Reopen parents of the active match without changing the index or selection.
    pub fn reveal_current_search_match(&mut self, cx: &mut Context<Self>) {
        self.sync_search_matcher();
        let matcher = &self.search_session.matcher;
        if let Some(i) = matcher.current() {
            let at = matcher.matched_ranges()[i].start;
            self.unfold_offset(at, cx);
            self.scroll_to_with_padding(at, None, ScrollPadding::SurroundingLines, cx);
        }
    }

    pub fn next_search_match(&mut self, cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.sync_search_matcher();
        let range = self.search_session.matcher.next()?;
        self.unfold_offset(range.start, cx);
        // Match order does not describe viewport direction after a manual
        // scroll. Always allow search navigation to reveal the active match.
        self.scroll_to_with_padding(range.end, None, ScrollPadding::SurroundingLines, cx);
        Some(range)
    }

    pub fn previous_search_match(&mut self, cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.sync_search_matcher();
        let range = self.search_session.matcher.next_back()?;
        self.unfold_offset(range.start, cx);
        // Match order does not describe viewport direction after a manual
        // scroll. Always allow search navigation to reveal the active match.
        self.scroll_to_with_padding(range.start, None, ScrollPadding::SurroundingLines, cx);
        Some(range)
    }

    /// Replace the current match and move on to the next one. Returns whether
    /// there was a match to replace.
    pub fn replace_current_search_match(
        &mut self,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_replaceable() {
            return false;
        }
        self.sync_search_matcher();
        let matcher = &mut self.search_session.matcher;
        if self.search_plan.is_some() || matcher.scope.is_some() {
            return self.replace_planned_matches(false, replacement, window, cx) > 0;
        }
        let Some(range) = matcher
            .matched_ranges()
            .get(matcher.current_match_index())
            .cloned()
        else {
            return false;
        };
        let next = matcher.peek().unwrap_or_else(|| range.clone());
        let direction = matcher
            .has_next_without_wrap()
            .then_some(MoveDirection::Down);
        if direction.is_none() {
            matcher.set_current_match_index(0);
        }
        matcher.begin_replacement();
        let range_utf16 = self.range_to_utf16(&range);
        self.scroll_to(next.end, direction, cx);
        self.replace_text_in_range_silent(Some(range_utf16), replacement, window, cx);
        true
    }

    /// Replace every match. Returns how many were replaced.
    pub fn replace_all_search_matches(
        &mut self,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        if !self.is_replaceable() {
            return 0;
        }
        self.sync_search_matcher();
        if self.search_plan.is_some() || self.search_session.matcher.scope.is_some() {
            return self.replace_planned_matches(true, replacement, window, cx);
        }
        let ranges = self.search_session.matcher.matched_ranges();
        if ranges.is_empty() {
            return 0;
        }
        let mut text = self.text.clone();
        for range in ranges.iter().rev() {
            text.replace(range.clone(), replacement);
        }
        self.search_session.matcher.begin_replacement();
        let count = ranges.len();
        self.replace_text_in_range_silent(Some(0..self.text.len()), &text.to_string(), window, cx);
        self.scroll_to(0, Some(MoveDirection::Down), cx);
        count
    }

    /// Keep the matches in step with an edit. A closed search skips the scan:
    /// it copies and searches the whole document, and nothing reads the
    /// matches until the search is resumed or navigated, which sync first.
    pub(super) fn update_search(&mut self, _cx: &mut gpui::App) {
        if !self.search_session.is_active() {
            return;
        }
        self.sync_search_matcher();
    }

    /// Recompute the matches if the text changed since the last scan.
    fn sync_search_matcher(&mut self) {
        if self.search_session.matcher.selection_scope().is_none() {
            self.search_session.matcher.update(&self.text);
        } else if self.search_session.matcher.text != self.text {
            self.refresh_scoped_search();
        } else {
            self.search_session.matcher.replacing = false;
        }
    }

    /// An input that is not `searchable` leaves the shortcut to its
    /// ancestors, so a custom search UI can take it.
    pub(super) fn on_action_search(&mut self, _: &Search, _: &mut Window, cx: &mut Context<Self>) {
        if !self.searchable {
            cx.propagate();
            return;
        }
        self.open_search(false, cx);
    }

    pub(super) fn on_action_replace(
        &mut self,
        _: &Replace,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.searchable {
            cx.propagate();
            return;
        }
        self.open_search(true, cx);
    }
}

impl Default for SearchMatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchMatcher {
    pub fn new() -> Self {
        Self {
            text: "".into(),
            query: None,
            unicode_query: None,
            matched_ranges: Rc::new(Vec::new()),
            current_match_ix: 0,
            replacing: false,
            whole_word: false,
            scope: None,
            body_only: false,
            replacement_error: None,
        }
    }

    /// Update the source text and recompute matches.
    pub fn update(&mut self, text: &Rope) {
        if self.text.eq(text) {
            self.replacing = false;
            return;
        }
        if let Some(scope) = &mut self.scope {
            // Unknown external edits must not widen a scoped replacement.
            scope.clear();
        }
        self.text = text.clone();
        self.update_matches();
    }

    pub fn update_query(&mut self, query: &str, case_insensitive: bool) {
        // CheKakObs: use the same Unicode simple case folding as reading mode.
        // Match the original string so offsets still refer to the original bytes.
        self.unicode_query = if case_insensitive && !query.is_empty() {
            regex::RegexBuilder::new(&regex::escape(query))
                .case_insensitive(true)
                .build()
                .ok()
        } else {
            None
        };
        self.query = (!query.is_empty()).then(|| {
            AhoCorasick::builder()
                .ascii_case_insensitive(case_insensitive)
                .build([query])
                .expect("failed to build input search query")
        });
        self.update_matches();
    }

    /// Require matches to be whole words, filtering the current text again.
    ///
    /// The setting is off by default and stays in effect when
    /// [`SearchMatcher::update_query`] changes the query, so a search UI only
    /// sets it when the user toggles the option. A match is kept when the
    /// characters around it on both sides are not word characters
    /// (`char::is_alphanumeric()` or `_`).
    pub fn set_whole_word(&mut self, whole_word: bool) {
        if self.whole_word == whole_word {
            return;
        }
        self.whole_word = whole_word;
        self.update_matches();
    }

    /// Whether matches must be whole words.
    pub fn is_whole_word(&self) -> bool {
        self.whole_word
    }

    pub fn replacement_error(&self) -> Option<&str> {
        self.replacement_error.as_deref()
    }

    /// The application computes the body boundary independently of selections.
    pub fn body_only(&self) -> bool {
        self.scope.is_some() && self.body_only
    }

    /// Current UTF-8 ranges. An empty slice means the scope is unavailable.
    pub fn selection_scope(&self) -> Option<&[Range<usize>]> {
        self.scope.as_deref()
    }

    pub fn matched_ranges(&self) -> Rc<Vec<Range<usize>>> {
        self.matched_ranges.clone()
    }

    pub fn current_match_index(&self) -> usize {
        self.current_match_ix
    }

    /// The index of the current match into [`SearchMatcher::matched_ranges`],
    /// `None` while there is no match.
    pub fn current(&self) -> Option<usize> {
        (!self.is_empty()).then_some(self.current_match_ix)
    }

    pub fn len(&self) -> usize {
        self.matched_ranges.len()
    }

    pub fn is_empty(&self) -> bool {
        self.matched_ranges.is_empty()
    }

    /// `2/5`: the current match and the total, `0/0` without matches.
    pub fn label(&self) -> String {
        let counts = format!("{}/{}", self.current().map_or(0, |i| i + 1), self.len());
        let counts = if self.scope.is_some() { format!("[{counts}]") } else { counts };
        if self.replacement_error.is_some() { format!("⚠ {counts}") } else { counts }
    }

    fn peek(&self) -> Option<Range<usize>> {
        self.next_index()
            .and_then(|ix| self.matched_ranges.get(ix).cloned())
    }

    fn has_next_without_wrap(&self) -> bool {
        self.current_match_ix < self.matched_ranges.len().saturating_sub(1)
    }

    pub fn update_cursor_by_offset(&mut self, offset: usize) {
        let ix = self.matched_ranges.partition_point(|range| range.end < offset);
        self.set_current_match_index(ix);
    }

    /// Preserve the current logical match while a replacement mutates text.
    fn begin_replacement(&mut self) {
        self.replacing = true;
    }

    fn set_current_match_index(&mut self, index: usize) {
        self.current_match_ix = index.min(self.matched_ranges.len().saturating_sub(1));
    }

    fn next_index(&self) -> Option<usize> {
        if self.is_empty() {
            None
        } else if self.has_next_without_wrap() {
            Some(self.current_match_ix + 1)
        } else {
            Some(0)
        }
    }

    // Own matches by their start byte. The right overlap covers the longest
    // possible literal match even when Unicode simple folding changes its
    // UTF-8 length. A match extending into the next window consumes its prefix.
    fn scan_span(
        &self,
        query: &AhoCorasick,
        span: &Range<usize>,
        buffer: &mut String,
        ranges: &mut Vec<Range<usize>>,
    ) {
        if span.is_empty() || span.end > self.text.len()
            || !self.text.is_char_boundary(span.start) || !self.text.is_char_boundary(span.end)
        {
            return;
        }
        let max_match = query.max_pattern_len().saturating_mul(if self.unicode_query.is_some() { 4 } else { 1 });
        let step = (128 * 1024).max(max_match);
        let mut start = span.start;
        while start < span.end {
            let mut cutoff = start.saturating_add(step).min(span.end);
            while !self.text.is_char_boundary(cutoff) { cutoff += 1; }
            let mut end = cutoff.saturating_add(max_match).min(span.end);
            while !self.text.is_char_boundary(end) { end += 1; }

            // Whole-word checks include real neighbours outside the selection.
            let mut left = start;
            let mut right = end;
            if self.whole_word && left > 0 {
                left -= 1;
                while !self.text.is_char_boundary(left) { left -= 1; }
            }
            if self.whole_word && right < self.text.len() {
                right += 1;
                while !self.text.is_char_boundary(right) { right += 1; }
            }
            buffer.clear();
            buffer.reserve(right - left);
            for chunk in self.text.slice(left..right).chunks() {
                buffer.push_str(chunk);
            }
            let part = &buffer[start - left..end - left];
            if !self.whole_word {
                // Keep the search engine's iterator state for dense matches.
                let mut consumed = cutoff;
                let mut accept = |hit: Range<usize>| {
                    if hit.start >= cutoff - start { return false; }
                    consumed = consumed.max(start + hit.end);
                    ranges.push(start + hit.start..start + hit.end);
                    true
                };
                if let Some(pattern) = &self.unicode_query {
                    for hit in pattern.find_iter(part) {
                        if !accept(hit.range()) { break; }
                    }
                } else {
                    for hit in query.find_iter(part.as_bytes()) {
                        if !accept(hit.range()) { break; }
                    }
                }
                start = consumed;
                continue;
            }
            let mut at = 0;
            while at < cutoff - start {
                let found = if let Some(pattern) = &self.unicode_query {
                    pattern.find_at(part, at).map(|m| m.range())
                } else {
                    query.find(&part.as_bytes()[at..]).map(|m| at + m.start()..at + m.end())
                };
                let Some(hit) = found else { break };
                if hit.start >= cutoff - start || hit.is_empty() { break; }
                let range = start + hit.start..start + hit.end;
                if has_whole_word_boundaries(buffer, &(range.start - left..range.end - left)) {
                    at = hit.end;
                    ranges.push(range);
                } else {
                    // A rejected substring must not hide an overlapping word.
                    at = hit.start + part[hit.start..].chars().next().unwrap().len_utf8();
                }
            }
            start = cutoff.max(start + at);
        }
    }

    fn update_matches(&mut self) {
        self.replacement_error = None;
        let mut ranges = Vec::new();
        if let Some(query) = &self.query {
            let full = 0..self.text.len();
            let spans = self.scope.as_deref().unwrap_or_else(|| std::slice::from_ref(&full));
            let mut buffer = String::new();
            for span in spans {
                self.scan_span(query, span, &mut buffer, &mut ranges);
            }
        }
        self.matched_ranges = Rc::new(ranges);
        if !self.replacing || self.is_empty() {
            self.current_match_ix = 0;
        } else {
            self.current_match_ix = self.current_match_ix.min(self.len() - 1);
        }
        self.replacing = false;
    }
}

fn has_whole_word_boundaries(text: &str, range: &Range<usize>) -> bool {
    let before = text[..range.start].chars().next_back();
    let after = text[range.end..].chars().next();
    !before.is_some_and(is_word_character) && !after.is_some_and(is_word_character)
}

fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

impl Iterator for SearchMatcher {
    type Item = Range<usize>;

    fn next(&mut self) -> Option<Self::Item> {
        let ix = self.next_index()?;
        self.current_match_ix = ix;
        self.matched_ranges.get(ix).cloned()
    }
}

impl DoubleEndedIterator for SearchMatcher {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.is_empty() {
            return None;
        }
        if self.current_match_ix == 0 {
            self.current_match_ix = self.len();
        }
        self.current_match_ix -= 1;
        self.matched_ranges.get(self.current_match_ix).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_navigates_and_preserves_replacement_position() {
        let mut matcher = SearchMatcher::new();
        matcher.update(&Rope::from("foo FOO foo"));
        matcher.update_query("foo", true);
        assert_eq!(&*matcher.matched_ranges(), &[0..3, 4..7, 8..11]);
        assert_eq!(matcher.next(), Some(4..7));
        assert_eq!(matcher.next_back(), Some(0..3));

        matcher.set_current_match_index(2);
        matcher.begin_replacement();
        matcher.update(&Rope::from("foo FOO bar"));
        assert_eq!(matcher.current_match_index(), 1);
    }

    #[test]
    fn next_wraps_to_start() {
        let mut matcher = SearchMatcher::new();
        matcher.update(&Rope::from(".....aaaaa.....aaaaa.....aaaaa"));
        matcher.update_query("aaaaa", false);
        matcher.set_current_match_index(2);
        assert_eq!(matcher.next(), Some(5..10));
    }

    #[test]
    fn a_query_set_without_the_panel_keeps_the_session_active_until_closed() {
        let mut session = SearchSession::default();
        assert!(!session.is_active());

        session.open(false, true);
        assert!(session.is_active());
        session.close();
        assert!(!session.is_active());

        // A custom search UI never opens the panel; setting a query is what
        // turns the match highlights on, and closing turns them off again.
        session.activate();
        assert!(session.is_active());
        assert!(!session.open);
        session.close();
        assert!(!session.is_active());
    }

    #[test]
    fn identical_query_keeps_the_current_match() {
        let mut session = SearchSession::default();
        session.update_query("foo", true);
        session.matcher.update(&Rope::from("foo bar foo baz foo"));
        session.matcher.update_cursor_by_offset(12);
        assert_eq!(session.matcher.current_match_index(), 2);

        // Reopening Find and the styled search panel's initial query echo both
        // update the session with the same query. Neither should reset the
        // previously active occurrence.
        session.update_query("foo", true);

        assert_eq!(session.matcher.current_match_index(), 2);
        assert_eq!(session.matcher.label(), "3/3");
    }

    #[test]
    fn replacement_keeps_current_match_index_on_next_match() {
        let mut matcher = SearchMatcher::new();
        matcher.update(&Rope::from("foo foo foo"));
        matcher.update_query("foo", true);
        assert_eq!(matcher.label(), "1/3");

        assert!(matcher.has_next_without_wrap());
        matcher.begin_replacement();
        matcher.update(&Rope::from("bar foo foo"));
        assert_eq!(matcher.current_match_index(), 0);
        assert_eq!(matcher.matched_ranges()[0], 4..7);
        assert_eq!(matcher.label(), "1/2");

        matcher.set_current_match_index(1);
        assert!(!matcher.has_next_without_wrap());
        matcher.set_current_match_index(0);
        matcher.begin_replacement();
        matcher.update(&Rope::from("bar foo bar"));
        assert_eq!(matcher.current_match_index(), 0);
        assert_eq!(matcher.matched_ranges()[0], 4..7);
        assert_eq!(matcher.label(), "1/1");
    }

    #[test]
    fn update_matches_clamps_current_match_index_while_replacing() {
        let mut matcher = SearchMatcher::new();
        matcher.update(&Rope::from("foo foo foo"));
        matcher.update_query("foo", true);
        matcher.set_current_match_index(2);
        matcher.begin_replacement();

        matcher.update(&Rope::from("foo xoo foo"));

        assert_eq!(matcher.len(), 2);
        assert_eq!(matcher.current_match_index(), 1);
        assert_eq!(matcher.label(), "2/2");
    }

    fn whole_word_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
        let mut matcher = SearchMatcher::new();
        matcher.update(&Rope::from(text));
        matcher.update_query(query, false);
        matcher.set_whole_word(true);
        matcher.matched_ranges().as_ref().clone()
    }

    #[test]
    fn whole_word_filters_ascii_separators_digits_and_underscores() {
        assert_eq!(whole_word_ranges("cat catalog", "cat"), vec![0..3]);
        assert_eq!(whole_word_ranges("catalog cat", "cat"), vec![8..11]);
        assert_eq!(whole_word_ranges("cat, cat.", "cat"), vec![0..3, 5..8]);
        assert_eq!(whole_word_ranges("cat_2 cat2 cat", "cat"), vec![11..14]);
        assert_eq!(whole_word_ranges("2cat cat3 cat", "cat"), vec![10..13]);
    }

    #[test]
    fn whole_word_checks_whole_unicode_characters_on_both_sides() {
        let text = "caté écat cat 猫cat cat猫 cat";
        assert_eq!(whole_word_ranges(text, "cat"), vec![12..15, 30..33]);

        // The same boundaries hold when the query itself is non-ASCII.
        assert_eq!(whole_word_ranges("猫 猫猫 猫", "猫"), vec![0..3, 11..14]);
    }

    #[test]
    fn whole_word_keeps_later_valid_overlapping_match() {
        // "a-a-" overlaps itself. The first occurrence ends before a word
        // character, but the second is a whole word; filtering only the
        // non-overlapping scan would miss it.
        assert_eq!(whole_word_ranges("a-a-a-", "a-a-"), vec![2..6]);
    }

    #[test]
    fn whole_word_persists_across_query_edits_and_combines_with_case_mode() {
        let text = "Cat cat CAT catalog";
        let mut matcher = SearchMatcher::new();
        matcher.update(&Rope::from(text));
        matcher.update_query("cat", true);
        assert_eq!(matcher.len(), 4);
        matcher.set_whole_word(true);
        assert!(matcher.is_whole_word());
        assert_eq!(matcher.matched_ranges().as_ref(), &[0..3, 4..7, 8..11]);

        matcher.update_query("Cat", false);
        assert!(matcher.is_whole_word());
        assert_eq!(matcher.matched_ranges().as_ref(), &[0..3]);

        matcher.update_query("cat", true);
        assert_eq!(matcher.matched_ranges().as_ref(), &[0..3, 4..7, 8..11]);

        matcher.set_whole_word(false);
        assert_eq!(
            matcher.matched_ranges().as_ref(),
            &[0..3, 4..7, 8..11, 12..15]
        );
    }
}
