use super::*;

impl<M: InputModeKind> InputBaseState<M> {
    pub fn has_replacement_plan(&self) -> bool {
        self.search_plan.is_some()
    }

    /// Use the same application policy as replace_planned_matches, without
    /// writing the editor, moving the cursor, or opening any folded regions.
    pub fn preview_search_replacement(&self, all: bool, value: &str) -> Option<ReplacementPreview> {
        if !self.is_replaceable() || self.is_composing() || value.contains(['\r', '\0'])
            || !self.search_text_is_current()
        {
            return None;
        }
        let matcher = &self.search_session.matcher;
        let index = matcher.current()?;
        let matches = matcher.matched_ranges();
        let hits = if all { matches.as_slice() } else { matches.get(index..=index)? };
        let src = self.value();
        let plan = self.search_plan?;
        let (span, output) = plan(&src, hits, value).ok()?;
        if span != (hits.first()?.start..hits.last()?.end)
            || span.is_empty() || !self.can_replace_exact_range(&span)
        {
            return None;
        }
        let line = |at| self.text.byte_to_line_idx(at, ropey::LineType::LF) + 1;
        Some(ReplacementPreview {
            matched: hits.len(),
            changed: hits.iter().filter(|hit| &src[(*hit).clone()] != value).count(),
            lines: line(span.start)..=line(span.end - 1),
            before_bytes: src.len(),
            after_bytes: src.len() - span.len() + output.len(),
            span,
        })
    }

    /// Optional application policy for both single and batch replacements.
    /// Keep it on the editor, independent of panel activation and query changes.
    pub fn search_replacement_plan(
        mut self,
        plan: fn(&str, &[Range<usize>], &str) -> Result<(Range<usize>, String), String>,
    ) -> Self {
        self.search_plan = Some(plan);
        self
    }

    /// A caller-provided document boundary keeps markup policy outside GPUI.
    pub fn search_body_start(mut self, boundary: fn(&Rope) -> Option<usize>) -> Self {
        self.search_session.body_start = Some(boundary);
        self
    }

    pub fn open_body_search(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.searchable || self.is_composing() || self.search_session.body_start.is_none() {
            return false;
        }
        let writable = self.is_replaceable();
        self.search_activation_revision = self.search_activation_revision.wrapping_add(1);
        self.search_session.open(true, writable);
        self.search_session.matcher.scope = None;
        self.set_search_body_only(true, cx)
    }

    pub(super) fn search_body_ranges(&self) -> Vec<Range<usize>> {
        let start = self.search_session.body_start.and_then(|boundary| boundary(&self.text));
        // Never fall back to whole-note replacement on malformed front matter.
        start.filter(|&at| at >= self.visible_start() && at <= self.text.len() && self.text.is_char_boundary(at))
            .map(|at| vec![at..self.text.len()]).unwrap_or_default()
    }

    // A body scope is semantic, unlike a set of arbitrary text selections.
    // Resolve it against the exact bytes being searched. Never widen a
    // previously protected or malformed header to byte zero implicitly.
    pub(crate) fn refresh_scoped_search(&mut self) {
        let visible = self.visible_start();
        let session = &mut self.search_session;
        let matcher = &mut session.matcher;
        let Some(scope) = &mut matcher.scope else { return };
        let anchor = matcher.matched_ranges.get(matcher.current_match_ix).map(|r| r.start);
        if matcher.body_only {
            let text = &self.text;
            let protected = scope.first().is_none_or(|r| r.start > 0);
            let start = session.body_start.and_then(|boundary| boundary(text));
            scope.clear();
            if let Some(at) = start
                && (!protected || at != 0)
                && at >= visible && text.is_char_boundary(at)
            {
                scope.push(at..text.len());
            }
        } else {
            // Recover only on exact document equality, including bytes outside
            // the selected regions. Exchanging snapshots supports undo/redo.
            let restored = session.previous_scope.as_ref()
                .filter(|old| old.0 == self.text && old.1.first().is_some_and(|r| r.start >= visible))
                .map(|old| old.1.clone());
            if !scope.is_empty() {
                session.previous_scope = Some(Rc::new((matcher.text.clone(), std::mem::take(scope))));
            } else if restored.is_some() {
                session.previous_scope = None;
            }
            *scope = restored.unwrap_or_default();
        }
        matcher.text = self.text.clone();
        matcher.update_matches();
        if let Some(at) = anchor {
            matcher.update_cursor_by_offset(at);
        }
    }

    pub fn set_search_body_only(&mut self, body: bool, cx: &mut Context<Self>) -> bool {
        if !self.search_session.open || !self.search_session.can_toggle_body() || self.is_composing() {
            return false;
        }
        let anchor = self.last_layout.as_ref().map(|l| l.visible_range_offset.start);
        let scope = body.then(|| self.search_body_ranges());
        let session = &mut self.search_session;
        session.previous_scope = None;
        session.anchor_offset = anchor;
        let matcher = &mut session.matcher;
        matcher.body_only = body;
        matcher.scope = scope;
        matcher.text = self.text.clone();
        matcher.replacing = false;
        matcher.replacement_error = None;
        matcher.update_matches();
        if let Some(at) = anchor {
            matcher.update_cursor_by_offset(at);
        }
        self.reveal_current_search_match(cx);
        cx.notify();
        true
    }

    /// Capture the current nonempty selections before focusing the panel.
    pub fn open_selection_search(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.searchable || self.is_composing() {
            return false;
        }
        let mut spans: Vec<_> = self
            .selections()
            .into_iter()
            .map(|(r, _)| r)
            .filter(|r| !r.is_empty())
            .collect();
        spans.sort_by_key(|r| r.start);
        if spans.is_empty()
            || spans[0].start < self.visible_start()
            || spans.windows(2).any(|p| p[0].end > p[1].start)
        {
            return false;
        }
        self.search_activation_revision = self.search_activation_revision.wrapping_add(1);
        let writable = self.is_replaceable();
        let session = &mut self.search_session;
        session.open(true, writable);
        session.previous_scope = None;
        session.anchor_offset = Some(spans[0].start);
        session.matcher.text = self.text.clone();
        session.matcher.scope = Some(spans);
        session.matcher.body_only = false;
        session.matcher.replacement_error = None;
        session.matcher.replacing = false;
        session.update_query(String::new(), session.case_insensitive);
        cx.notify();
        true
    }

    /// Keep range ends relative to the original hits, even for replacements
    /// that introduce new matches. No text between selections is transformed.
    pub fn replace_planned_matches(
        &mut self,
        all: bool,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        if !self.is_replaceable() || self.is_composing() || value.contains(['\r', '\0']) {
            return 0;
        }
        self.sync_search_matcher();
        let matcher = &self.search_session.matcher;
        let mut spans = matcher.scope.clone();
        let Some(index) = matcher.current() else {
            return 0;
        };
        let matches = matcher.matched_ranges();
        let hits = if all {
            matches.as_slice()
        } else {
            &matches[index..=index]
        };
        let start = hits[0].start;
        let end = hits.last().unwrap().end;
        let Some(plan) = self.search_plan else {
            return 0;
        };
        let (range, output) = match plan(&self.text.to_string(), hits, value) {
            Ok(edit) => edit,
            Err(error) => {
                self.search_session.matcher.replacement_error = Some(error);
                cx.notify();
                return 0;
            }
        };
        if range != (start..end) {
            return 0;
        }
        let mut removed = 0;
        let mut next = 0;
        for span in spans.iter_mut().flatten() {
            let from = span.start - removed + next * value.len();
            while next < hits.len() && hits[next].start < span.end {
                let hit = &hits[next];
                if hit.start < span.start || hit.end > span.end {
                    return 0;
                }
                removed += hit.len();
                next += 1;
            }
            *span = from..span.end - removed + next * value.len();
        }
        if (spans.is_some() && next != hits.len())
            || !self.replace_exact_edit(range, output, window, cx)
        {
            return 0;
        }
        let matcher = &mut self.search_session.matcher;
        if let Some(spans) = spans.filter(|_| !matcher.body_only()) {
            matcher.text = self.text.clone();
            matcher.scope = Some(spans);
            matcher.update_matches();
        } else {
            matcher.replacement_error = None;
        }
        self.reveal_search_from(if all { 0 } else { start + value.len() }, cx);
        cx.notify();
        hits.len()
    }
}

impl<M: InputModeKind> InputBaseState<M> {
    /// Open only folds intersecting the requested selections.
    pub fn unfold_selection_ranges<'a>(
        &mut self,
        ranges: impl Iterator<Item = &'a Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        let folds = self.display_map().folded_ranges();
        if folds.is_empty() {
            return;
        }
        let line = |at| self.text().byte_to_line_idx(at, ropey::LineType::LF);
        let mut rows: Vec<_> = ranges.map(|r| (line(r.start), line(r.end))).collect();
        // Selections are disjoint, so sorting by start also orders their ends.
        rows.sort_unstable();
        let open: Vec<_> = folds
            .iter()
            .filter(|r| {
                let i = rows.partition_point(|&(_, end)| end <= r.start_line);
                rows.get(i).is_some_and(|&(start, _)| start < r.end_line)
            })
            .map(|r| r.start_line)
            .collect();
        if !open.is_empty() {
            for row in open {
                self.display_map.set_folded(row, false);
            }
            cx.notify();
        }
    }

    pub fn search_text_is_current(&self) -> bool {
        self.search_session.matcher.text.eq(self.text())
    }

    pub fn search_selection_available(&self, all: bool) -> bool {
        let session = &self.search_session;
        if !session.open || self.is_composing() {
            return false;
        }
        let ranges = session.matcher.matched_ranges();
        let Some(i) = session.matcher.current() else {
            return false;
        };
        let visible = |r: &Range<usize>| r.start >= self.visible_start() && !r.is_empty();
        if !all {
            return ranges.get(i).is_some_and(visible);
        }
        self.is_multi_line()
            && ranges.len() <= 4096
            && ranges.iter().all(visible)
            && ranges.windows(2).all(|p| p[0].end < p[1].start)
    }

    /// The first selection remains the primary one even after wrapping.
    pub fn select_search_matches(
        &mut self,
        all: bool,
        expected: &Rc<Vec<Range<usize>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.sync_search_matcher();
        let matcher = &self.search_session.matcher;
        if !Rc::ptr_eq(expected, &matcher.matched_ranges()) || !self.search_selection_available(all)
        {
            return None;
        }
        let primary = matcher.current()?;
        let mut selections = vec![(expected[primary].clone(), false)];
        if all {
            selections.extend(
                expected
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != primary)
                    .map(|(_, r)| (r.clone(), false)),
            );
        }
        let count = selections.len();
        self.close_search(cx);
        self.unfold_selection_ranges(selections.iter().map(|(r, _)| r), cx);
        self.focus(window, cx);
        self.set_selections(selections, cx);
        Some(count)
    }
}
