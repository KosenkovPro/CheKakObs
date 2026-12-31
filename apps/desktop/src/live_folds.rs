use super::*;
use gpui_component::input::{FoldRange, InputHitArea};
use std::collections::BTreeMap;

type Key = (String, usize);
pub(super) type Choices = BTreeMap<Key, bool>;

pub(super) struct Fold {
    range: FoldRange,
    marker: usize,
    key: Key,
    arrow: Option<usize>,
    list: Option<(usize, usize)>, // nesting depth and marker byte width
    columns: Option<usize>,
    closed: bool,
}
impl Fold {
    fn contains_selection(&self, editor: &EditorState) -> bool {
        editor.selections().iter().any(|(r, _)| {
            let at = |b| editor.text().byte_to_line_idx(b, LineType::LF);
            at(r.start) < self.range.end_line
                && (self.key.0 == "---" || at(r.end) > self.range.start_line)
        })
    }
}

pub(super) fn split_markers(
    src: &str,
    folds: Vec<vault::LiveFold>,
    parts: &mut projection::Parts,
) -> Vec<Fold> {
    if folds.is_empty() {
        return vec![];
    }
    let mut names = BTreeMap::new();
    let mut result = Vec::new();
    let mut rows = folds.into_iter().peekable();
    for (mut r, c) in std::mem::take(parts) {
        while rows.peek().is_some_and(|f| f.marker < r.start) {
            rows.next();
        }
        if rows.peek().is_some_and(|f| f.marker == r.start) && r.len() > 1 && c.is_some() {
            let f = rows.next().unwrap();
            let title = src[f.marker..].split('\n').next().unwrap();
            let occurrence = names.entry(title).or_insert(0);
            result.push(Fold {
                range: FoldRange::new(f.row, f.end),
                marker: f.marker,
                key: (title.to_owned(), *occurrence),
                arrow: Some(parts.len()),
                columns: None,
                list: None,
                closed: f.closed,
            });
            *occurrence += 1;
            parts.push((r.start..r.start + 1, Some('▾')));
            r.start += 1;
        }
        parts.push((r, c));
    }
    result
}

// Use the original Rope for line numbers. CommonMark permits multiple
// containers on one line, but the display map has one fold per header.
pub(super) fn append_lists(
    folds: &mut Vec<Fold>,
    input: &Rope,
    src: &str,
    items: &[vault::LiveListItem],
) -> (Vec<usize>, Arc<[usize]>) {
    let mut list_rows = Vec::with_capacity(items.len());
    let mut leaves = Vec::new();
    let mut names = BTreeMap::new();
    let mut previous_row = None;
    for item in items {
        let marker = item.marker.start;
        if item.end <= marker {
            continue;
        }
        let row = input.byte_to_line_idx(marker, LineType::LF);
        let end = input.byte_to_line_idx(item.end, LineType::LF) + 1;
        if previous_row == Some(row) {
            continue;
        }
        previous_row = Some(row);
        list_rows.push(row);
        if end <= row + 1 {
            leaves.push(row);
            continue;
        }
        let start = input.line_to_byte_idx(row, LineType::LF);
        let title = src[start..]
            .split('\n')
            .next()
            .unwrap()
            .trim_end_matches('\r');
        let occurrence = names.entry(title).or_insert(0);
        folds.push(Fold {
            range: FoldRange::new(row, end),
            marker,
            key: (format!("\0list/{title}"), *occurrence),
            arrow: None,
            list: Some((item.depth, item.marker.len())),
            columns: None,
            closed: false,
        });
        *occurrence += 1;
    }
    // Existing callouts and YAML win ties. For list-only ties keep the outer item.
    folds.sort_by_key(|f| f.range.start_line);
    folds.dedup_by_key(|f| f.range.start_line);
    (leaves, list_rows.into())
}

pub(super) fn append_sections(
    folds: &mut Vec<Fold>,
    input: &Rope,
    src: &str,
    live: bool,
) -> Arc<Vec<vault::SectionFold>> {
    let mut sections = vault::section_folds(src);
    let mut names = BTreeMap::new();
    for h in &mut sections {
        // Source keeps the underline. Preview already hides it independently
        // of manual folds, so the control belongs on the last title line.
        if !live {
            h.header_row = h.body_row - 1;
        }
        if h.end <= h.body_row {
            continue;
        }
        let start = input.line_to_byte_idx(h.row, LineType::LF);
        let body = input.line_to_byte_idx(h.body_row, LineType::LF);
        let title = src[start..body].trim_end();
        let occurrence = names.entry(title).or_insert(0);
        folds.push(Fold {
            range: FoldRange::new(h.header_row, h.end),
            marker: input.line_to_byte_idx(h.header_row, LineType::LF),
            key: (format!("\0section/{title}"), *occurrence),
            arrow: None,
            list: None,
            columns: None,
            closed: false,
        });
        *occurrence += 1;
    }
    folds.sort_by_key(|f| f.range.start_line);
    folds.dedup_by_key(|f| f.range.start_line);
    Arc::new(sections)
}

pub(crate) struct IndentInfo {
    pub end: usize,
    pub list_depth: Option<usize>,
    pub columns: Option<usize>,
}

pub(super) fn append_plain(
    folds: &mut Vec<Fold>,
    input: &Rope,
    src: &str,
    tab_size: u8,
    leaves: &mut Vec<usize>,
) {
    let mut names = BTreeMap::new();
    for item in vault::indent_rows(src, tab_size) {
        if item.end <= item.row + 1 {
            leaves.push(item.row);
            continue;
        }
        let marker = input.line_to_byte_idx(item.row, LineType::LF);
        let title = src[marker..]
            .split('\n')
            .next()
            .unwrap()
            .trim_end_matches('\r');
        let occurrence = names.entry(title).or_insert(0);
        folds.push(Fold {
            range: FoldRange::new(item.row, item.end),
            marker,
            key: (format!("\0indent/{title}"), *occurrence),
            arrow: None,
            list: None,
            columns: Some(item.columns),
            closed: false,
        });
        *occurrence += 1;
    }
    // Markdown containers take precedence if a row has a specialised control.
    folds.sort_by_key(|f| f.range.start_line);
    folds.dedup_by_key(|f| f.range.start_line);
}

// A later syntax update must not re-enable a disabled Markdown fold.
pub(super) fn apply_preferences(
    folds: &mut Vec<Fold>,
    settings: vault::Folding,
    mut suppressed: Vec<usize>,
) -> Vec<usize> {
    suppressed.retain(|row| {
        folds
            .binary_search_by_key(row, |f| f.range.start_line)
            .is_err()
    });
    folds.retain(|fold| {
        let keep = fold.arrow.is_some()
            || if fold.list.is_some() || fold.columns.is_some() {
                settings.indents
            } else {
                settings.headings
            };
        if !keep {
            suppressed.push(fold.range.start_line);
        }
        keep
    });
    suppressed.sort_unstable();
    suppressed.dedup();
    suppressed
}

// A grammar can finish after workspace restoration. Keep only unresolved
// coordinates, scoped to this editor and its current fold reset generation.
#[derive(Default)]
pub(super) struct DeferredFolds {
    source: Option<Rope>,
    reset: u64,
    checked: Option<u64>,
    ranges: Vec<(usize, usize)>,
}

impl DeferredFolds {
    pub(super) fn start(&mut self, editor: &EditorState, ranges: Vec<(usize, usize)>) {
        self.source = (!ranges.is_empty()).then(|| editor.text().clone());
        self.reset = editor.display_map().fold_reset();
        self.checked = None;
        self.ranges = ranges;
    }

    pub(super) fn current(&self, editor: &EditorState) -> &[(usize, usize)] {
        if self.reset == editor.display_map().fold_reset()
            && self
                .source
                .as_ref()
                .is_some_and(|s| ropes_are_instances(s, editor.text()))
        {
            &self.ranges
        } else {
            &[]
        }
    }

    pub(super) fn needs_sync(&mut self, editor: &EditorState) -> bool {
        if self.ranges.is_empty() {
            return false;
        }
        if self.current(editor).is_empty() {
            *self = Self::default();
            return false;
        }
        self.checked != Some(editor.display_map().candidate_revision())
    }

    pub(super) fn apply(&mut self, editor: &mut EditorState, cx: &mut Context<EditorState>) {
        if !self.needs_sync(editor) {
            return;
        }
        self.checked = Some(editor.display_map().candidate_revision());
        let source = editor.text();
        let candidates = editor.fold_candidates();
        let mut selections: Vec<_> = editor
            .selections()
            .into_iter()
            .map(|(r, _)| {
                (
                    source.byte_to_line_idx(r.start, LineType::LF),
                    source.byte_to_line_idx(r.end, LineType::LF),
                )
            })
            .collect();
        selections.sort_unstable();
        let mut rows = Vec::new();
        self.ranges.retain(|&(row, end)| {
            let Ok(i) = candidates.binary_search_by_key(&row, |r| r.start_line) else {
                return true;
            };
            // Consume a resolved entry once, including a changed boundary
            // or a block now occupied by the cursor. Never retry after a jump.
            let first = selections.partition_point(|&(_, last)| last <= row);
            if candidates[i].end_line == end
                && selections.get(first).is_none_or(|&(start, _)| start >= end)
            {
                rows.push(row);
            }
            false
        });
        if self.ranges.is_empty() {
            *self = Self::default();
        }
        if !rows.is_empty() {
            editor.set_initial_folded_lines(rows, cx);
        }
    }

    pub(super) fn restore_mirror(
        &mut self,
        model: &Snapshot,
        saved: &vault::EditorFolds,
        editor: &mut EditorState,
        cx: &mut Context<EditorState>,
    ) {
        let lines = model
            .source
            .byte_to_line_idx(model.source.len(), LineType::LF)
            + 1;
        let ranges = saved
            .ranges
            .iter()
            .filter_map(|&(row, end, closed)| {
                let (row, end) = (row as usize, end as usize);
                if !closed || end > lines {
                    return None;
                }
                if let Ok(i) = model
                    .folds
                    .binary_search_by_key(&row, |f| f.range.start_line)
                {
                    if model.folds[i].range.end_line != end {
                        return None;
                    }
                } else if model.title_row(row) || model.suppressed.binary_search(&row).is_ok() {
                    return None;
                }
                Some((row, end))
            })
            .collect();
        editor.unfold_all(cx);
        self.start(editor, ranges);
        self.apply(editor, cx);
    }
}

impl Index {
    pub(crate) fn saved_folds(&self, editor: &EditorState) -> Option<vault::EditorFolds> {
        if editor.is_composing() {
            return None;
        }
        if let Some((reset, saved)) = self.4.borrow().as_ref()
            && *reset == editor.display_map().fold_reset()
        {
            return Some(saved.clone());
        }
        let current = self.0.borrow();
        let s = current
            .as_ref()
            .filter(|s| ropes_are_instances(&s.source, editor.text()))?;
        Self::capture_ranges(s, editor, s.waiting_folds.current(editor))
    }

    pub(super) fn mirror_folds(
        &self,
        editor: &EditorState,
        waiting: &DeferredFolds,
    ) -> Option<vault::EditorFolds> {
        let data = self.0.borrow();
        let s = data.as_ref().filter(|s| &s.source == editor.text())?;
        Self::capture_ranges(s, editor, waiting.current(editor))
    }

    fn capture_ranges(
        s: &Snapshot,
        editor: &EditorState,
        waiting: &[(usize, usize)],
    ) -> Option<vault::EditorFolds> {
        let map = editor.display_map();
        if s.folds.is_empty() && map.folded_ranges().is_empty() && waiting.is_empty() {
            return None;
        }
        let mut ranges = BTreeMap::new();
        for &(row, end) in waiting {
            ranges.insert(row, (end, true));
        }
        // An open callout can have a collapsed Markdown default. Capture
        // both states without persisting the title used for in-memory edits.
        for f in &s.folds {
            if f.arrow.is_some() {
                let row = f.range.start_line;
                ranges.insert(row, (f.range.end_line, map.is_folded_at(row)));
            }
        }
        for r in map.folded_ranges() {
            ranges.insert(r.start_line, (r.end_line, true));
        }
        if ranges.len() > vault::EditorFolds::MAX {
            return None;
        }
        let saved = vault::EditorFolds {
            digest: s.digest,
            ranges: ranges
                .into_iter()
                .map(|(row, (end, closed))| {
                    Some((u32::try_from(row).ok()?, u32::try_from(end).ok()?, closed))
                })
                .collect::<Option<_>>()?,
        };
        saved.valid().then_some(saved)
    }

    pub(crate) fn queue_folds(&self, view: &vault::View, editor: &EditorState) {
        self.1.table_anchor.queue(view, editor);
        *self.4.borrow_mut() = view
            .editor_folds
            .as_ref()
            .filter(|s| s.valid())
            .map(|s| (editor.display_map().fold_reset(), s.clone()));
    }
}

impl Snapshot {
    pub(super) fn restore_folds(
        &mut self,
        saved: &vault::EditorFolds,
        editor: &mut EditorState,
        choices: &mut Choices,
        cx: &mut Context<EditorState>,
    ) {
        let mut waiting = Vec::new();
        let lines = self
            .source
            .byte_to_line_idx(self.source.len(), LineType::LF)
            + 1;
        let mut desired = BTreeMap::new();
        for &(row, end, closed) in &saved.ranges {
            let (row, end) = (row as usize, end as usize);
            if end > lines {
                continue;
            }
            if let Ok(i) = self
                .folds
                .binary_search_by_key(&row, |f| f.range.start_line)
            {
                if self.folds[i].range.end_line == end {
                    desired.insert(row, closed);
                }
            } else if closed && !self.title_row(row) && self.suppressed.binary_search(&row).is_err()
            {
                waiting.push((row, end));
            }
        }
        for f in &self.folds {
            let closed = desired
                .get(&f.range.start_line)
                .copied()
                .unwrap_or(f.arrow.is_some() && f.closed);
            choices.insert(f.key.clone(), closed);
        }
        editor.unfold_all(cx);
        self.install(editor, choices, cx);
        self.waiting_folds.start(editor, waiting);
        self.waiting_folds.apply(editor, cx);
    }

    pub(super) fn yaml_end(&self) -> Option<usize> {
        self.folds
            .first()
            .filter(|h| h.key.0 == "---")
            .map(|h| h.range.end_line)
    }

    fn title_row(&self, row: usize) -> bool {
        let i = self.sections.partition_point(|h| h.body_row <= row);
        self.sections.get(i).is_some_and(|h| h.row <= row)
    }

    pub(super) fn install(
        &mut self,
        editor: &mut EditorState,
        choices: &mut Choices,
        cx: &mut Context<EditorState>,
    ) {
        let mut previous = std::mem::take(choices);
        if !self.projected {
            // Callouts and YAML belong to Live Preview only.
            previous.retain(|key, value| {
                if key.0.starts_with('\0') {
                    return true;
                }
                choices.insert(key.clone(), *value);
                false
            });
        }
        let prefix = self
            .folds
            .first()
            .filter(|f| f.key.0 == "---" && self.properties_label.as_deref() == Some(""))
            .map(|f| f.range);
        editor.set_hidden_prefix(prefix, cx);
        if self.folds.is_empty() && self.sections.is_empty() && self.suppressed.is_empty() {
            return;
        }
        let mut candidates = Vec::new();
        let mut closed = Vec::new();
        for f in &mut self.folds {
            f.closed =
                previous.get(&f.key).copied().unwrap_or(f.closed) && !f.contains_selection(editor);
            choices.insert(f.key.clone(), f.closed);
            if let Some(arrow) = f.arrow {
                self.parts[arrow].1 = Some(if f.closed { '▸' } else { '▾' });
            }
            candidates.push(f.range);
            if f.closed {
                closed.push(f.range.start_line)
            }
        }
        // Keep highlighter folds elsewhere in the buffer. A callout owns its header.
        for r in editor.display_map().folded_ranges().to_vec() {
            if let Ok(i) = self
                .folds
                .binary_search_by_key(&r.start_line, |f| f.range.start_line)
                && (!self.folds[i].closed || self.folds[i].range != r)
            {
                editor.set_folded(r.start_line, false, cx);
            }
        }
        candidates.extend(editor.fold_candidates().iter().copied().filter(|r| {
            !self.title_row(r.start_line) && self.suppressed.binary_search(&r.start_line).is_err()
        }));
        editor.apply_highlighter_fold_candidates(candidates, cx);
        editor.set_initial_folded_lines(closed, cx);
        // Revealing the first body byte before the async fold can scroll a long
        // YAML header above the viewport. Only realign the initial body caret.
        if previous.is_empty()
            && let Some(f) = self.folds.first()
            && f.closed
            && f.key.0 == "---"
            && editor.selections().len() == 1
        {
            let at = self.source.line_to_byte_idx(f.range.end_line, LineType::LF);
            if editor.selected_range() == (at..at) {
                editor.set_scroll_y_f64(0., cx);
            }
        }
    }

    pub(super) fn remove(&self, editor: &mut EditorState, cx: &mut Context<EditorState>) {
        if self.folds.is_empty() {
            return;
        }
        editor.set_hidden_prefix(None, cx);
        let candidates = editor
            .fold_candidates()
            .iter()
            .copied()
            .filter(|r| {
                self.folds
                    .binary_search_by_key(&r.start_line, |f| f.range.start_line)
                    .ok()
                    .is_none_or(|i| self.folds[i].range != *r)
            })
            .collect();
        editor.apply_highlighter_fold_candidates(candidates, cx);
    }

    // A background Markdown parse can arrive after Live Preview. It replaces
    // all candidates, including the end lines of already folded callouts.
    pub(super) fn missing_ranges(&self, editor: &EditorState) -> bool {
        let candidates = editor.fold_candidates();
        if !self.suppressed.is_empty()
            && candidates
                .iter()
                .any(|r| self.suppressed.binary_search(&r.start_line).is_ok())
        {
            return true;
        }
        // Reject a syntax fold on an empty title or an extra line of a
        // multi-line title. A background highlighter can reintroduce either.
        if self.sections.iter().any(|h| {
            let at = candidates.partition_point(|r| r.start_line < h.row);
            candidates[at..]
                .iter()
                .take_while(|r| r.start_line < h.body_row)
                .any(|r| {
                    (r.start_line != h.header_row || h.end <= h.body_row)
                        && self
                            .folds
                            .binary_search_by_key(&r.start_line, |f| f.range.start_line)
                            .is_err()
                })
        }) {
            return true;
        }
        self.folds.iter().any(|f| {
            candidates
                .binary_search_by_key(&f.range.start_line, |r| r.start_line)
                .map_or(true, |i| candidates[i] != f.range)
        })
    }

    pub(super) fn form_height(&self) -> Option<usize> {
        let f = self.folds.first()?;
        (self
            .properties_label
            .as_ref()
            .is_some_and(|label| !label.is_empty())
            && f.range.start_line == 0
            && f.key.0 == "---"
            && f.closed)
            .then_some((f.range.end_line * 3 / 2).clamp(4, 10))
    }

    pub(super) fn sync_arrows(&mut self, editor: &EditorState, choices: &mut Choices) -> bool {
        let mut changed = false;
        let closed = editor.display_map().folded_ranges();
        for f in &mut self.folds {
            let now = closed
                .binary_search_by_key(&f.range.start_line, |r| r.start_line)
                .is_ok();
            if now != f.closed {
                f.closed = now;
                choices.insert(f.key.clone(), now);
                if let Some(arrow) = f.arrow {
                    self.parts[arrow].1 = Some(if now { '▸' } else { '▾' });
                }
                changed = true;
            }
        }
        if self.properties_label.as_deref() == Some("")
            && let Some(f) = self.folds.first()
            && f.range.start_line == 0
            && let Some(arrow) = f.arrow
        {
            // Keep the editable line and its cursor mapping. Hide only the
            // projected delimiter while the YAML is folded.
            self.parts[arrow].1 = (!f.closed).then_some('▾');
            self.parts[arrow + 1].1 = None;
        }
        changed
    }

    fn list_at(&self, editor: &EditorState, point: Point<Pixels>) -> Option<usize> {
        if !ropes_are_instances(editor.text(), &self.source) {
            return None;
        }
        self.list_at_view(editor, point, &self.active)
    }

    pub(super) fn list_at_view(
        &self,
        editor: &EditorState,
        point: Point<Pixels>,
        active: &[Range<usize>],
    ) -> Option<usize> {
        if !self.projected || editor.is_composing() {
            return None;
        }
        let hit = editor.hit_test(point)?;
        let InputHitArea::Text { offset, .. } = hit.area else {
            return None;
        };
        if hit.spacer {
            return None;
        }
        // Hit testing snaps to the nearer caret, which may be after the glyph.
        let first = self
            .spans
            .partition_point(|(r, _)| r.start < offset.saturating_sub(10));
        self.spans[first..]
            .iter()
            .take_while(|(r, _)| r.start <= offset)
            .find_map(|(r, k)| {
                if r.end < offset
                    || !matches!(k, LiveStyle::Bullet(_) | LiveStyle::OrderedMarker)
                    || active.iter().any(|a| a.contains(&r.start))
                {
                    return None;
                }
                editor
                    .range_to_bounds(r)?
                    .contains(&point)
                    .then_some(r.start)
            })
    }

    pub(super) fn style_mirror_lists(
        &self,
        styles: &mut [TextDecoration],
        editor: &EditorState,
        light: bool,
        hovered: Option<usize>,
    ) {
        let collapsed = colors::list_marker(light, true);
        let hover = colors::get(light, "--list-marker-color-hover");
        for style in styles {
            if hovered == Some(style.range.start)
                && let Some(color) = hover
            {
                style.style.color = Some(color.into());
            } else if let Ok(i) = self
                .folds
                .binary_search_by_key(&style.range.start, |f| f.marker)
                && self.folds[i].list.is_some()
                && editor
                    .display_map()
                    .is_folded_at(self.folds[i].range.start_line)
                && style.style.fade_out.is_none()
            {
                style.style.color = Some(collapsed.into());
            }
        }
    }

    pub(super) fn style_lists(&self, styles: &mut [TextDecoration], light: bool) {
        let collapsed = colors::list_marker(light, true);
        let hover = colors::get(light, "--list-marker-color-hover");
        for style in styles {
            let at = style.range.start;
            if self.hovered_list == Some(at)
                && let Some(color) = hover
            {
                style.style.color = Some(color.into());
            } else if let Ok(i) = self.folds.binary_search_by_key(&at, |f| f.marker)
                && self.folds[i].list.is_some()
                && self.folds[i].closed
                && style.style.fade_out.is_none()
            {
                style.style.color = Some(collapsed.into());
            }
        }
    }

    fn arrow_at(
        &self,
        editor: &EditorState,
        point: Point<Pixels>,
        media: &live_media::Media,
    ) -> Option<usize> {
        if !ropes_are_instances(editor.text(), &self.source) {
            return None;
        }
        self.arrow_in_view(editor, point, media, &self.active)
    }

    pub(super) fn mirror_arrow(
        &self,
        editor: &EditorState,
        point: Point<Pixels>,
        media: &live_media::Media,
        active: &[Range<usize>],
    ) -> Option<(usize, bool)> {
        let i = self.arrow_in_view(editor, point, media, active)?;
        let fold = &self.folds[i];
        Some((fold.range.start_line, fold.key.0 == "---"))
    }

    fn arrow_in_view(
        &self,
        editor: &EditorState,
        point: Point<Pixels>,
        media: &live_media::Media,
        active: &[Range<usize>],
    ) -> Option<usize> {
        if self.folds.is_empty() || editor.is_composing() || !self.projected {
            return None;
        }
        let hit = editor.hit_test(point)?;
        if hit.spacer || !matches!(hit.area, InputHitArea::Text { .. }) {
            return None;
        }
        let i = self
            .folds
            .binary_search_by_key(&hit.row?, |f| f.range.start_line)
            .ok()?;
        let f = &self.folds[i];
        if f.arrow.is_none() && f.list.is_none() {
            return None;
        }
        if f.range.start_line == 0
            && editor.display_map().is_folded_at(0)
            && self.properties_label.as_deref() == Some("")
        {
            return None;
        }
        if active.iter().any(|r| r.contains(&f.marker)) {
            return None;
        }
        let end = if let Some((_, width)) = f.list {
            // A task owns its checkbox. Never use a hidden dash as a toggle.
            let index = self.spans.partition_point(|(r, _)| r.start < f.marker);
            if !self.spans[index..]
                .iter()
                .take_while(|(r, _)| r.start == f.marker)
                .any(|(_, k)| matches!(k, LiveStyle::Bullet(_) | LiveStyle::OrderedMarker))
            {
                return None;
            }
            f.marker + width
        } else if f.key.0 == "---" {
            3
        } else {
            f.marker + 1
        };
        let slot = editor.range_to_bounds(&(f.marker..end))?;
        if slot.contains(&point) {
            return Some(i);
        }
        // A transformed bullet can extend past its slot. Only accept hits
        // on the same logical row, never steal a click from another line.
        let markers = media.markers.borrow();
        let marker = &markers[markers
            .binary_search_by_key(&f.marker, |m| m.range.start)
            .ok()?];
        let dot = marker.dot.as_ref()?;
        let origin = gpui::point(
            slot.left(),
            slot.top() + (slot.size.height - dot.side) * 0.5,
        );
        let bounds = Bounds::new(origin, size(dot.side, dot.side));
        (marker.projected.get() && dot.ink_bounds(bounds).contains(&point)).then_some(i)
    }
}

impl Desk {
    pub(crate) fn hover_list(&self, id: EntityId, point: Option<Point<Pixels>>, cx: &mut App) {
        if !self.live_for(id) {
            return;
        }
        let Some((_, view)) = self
            .media_views()
            .find(|(_, v)| !v.reading && v.e.entity_id() == id)
        else {
            return;
        };
        let mut data = view.live.0.borrow_mut();
        let Some(s) = data.as_mut() else { return };
        let next = point
            .filter(|_| colors::get(self.appearance.light, "--list-marker-color-hover").is_some())
            .and_then(|p| s.list_at(view.e.read(cx), p));
        if s.hovered_list != next {
            s.hovered_list = next;
            drop(data);
            view.e.update(cx, |_, cx| cx.notify());
        }
    }

    pub(crate) fn mirror_for(
        &self,
        field: &Entity<EditorState>,
    ) -> Option<&crate::popout::linked::Linked> {
        self.window_rows
            .values()
            .chain(self.main_links.iter())
            .chain(self.grid.branches.iter().map(|(_, p)| &p.branch_links))
            .flat_map(|row| row.links.values())
            .find(|link| link.editor().as_ref() == Some(field))
            .map(Rc::as_ref)
    }

    pub(crate) fn deferred_editor_folds(&self, field: &Entity<EditorState>, cx: &App) -> usize {
        if let Some(link) = self.mirror_for(field) {
            return link.deferred_count(cx);
        }
        self.media_views()
            .find(|(_, v)| v.e == field)
            .map_or(0, |(_, v)| {
                v.live
                    .0
                    .borrow()
                    .as_ref()
                    .map_or(0, |s| s.waiting_folds.current(field.read(cx)).len())
            })
    }

    pub(crate) fn restoring_editor_folds(&self, field: &Entity<EditorState>) -> bool {
        self.media_views()
            .any(|(_, v)| v.e == field && v.live.4.borrow().is_some())
            || self.mirror_for(field).is_some_and(|link| link.restoring())
    }

    fn fold_model(
        &self,
        field: &Entity<EditorState>,
        cx: &App,
    ) -> Option<std::cell::Ref<'_, Snapshot>> {
        let editor = field.read(cx);
        let (model, source) =
            if let Some((_, view)) = self.media_views().find(|(_, v)| !v.reading && v.e == field) {
                (view.live, editor)
            } else {
                let t = self.link_source(self.mirror_for(field)?.source)?;
                let source = t.e.read(cx);
                if source.is_composing() || source.text() != editor.text() {
                    return None;
                }
                (&t.live, source)
            };
        let s = std::cell::Ref::filter_map(model.0.borrow(), Option::as_ref).ok()?;
        (s.projected == self.live_for(field.entity_id())
            && s.folding == self.workspace.folding()
            && ropes_are_instances(source.text(), &s.source)
            && !s.missing_ranges(editor))
        .then_some(s)
    }

    pub(crate) fn editor_sections(
        &self,
        field: &Entity<EditorState>,
        cx: &App,
    ) -> Option<Arc<Vec<vault::SectionFold>>> {
        Some(self.fold_model(field, cx)?.sections.clone())
    }

    pub(crate) fn editor_indent_folds(
        &self,
        field: &Entity<EditorState>,
        cx: &App,
    ) -> Option<BTreeMap<usize, IndentInfo>> {
        let s = self.fold_model(field, cx)?;
        Some(
            s.folds
                .iter()
                .filter_map(|f| {
                    (f.list.is_some() || f.columns.is_some()).then_some((
                        f.range.start_line,
                        IndentInfo {
                            end: f.range.end_line,
                            list_depth: f.list.map(|(depth, _)| depth),
                            columns: f.columns,
                        },
                    ))
                })
                .collect(),
        )
    }

    pub(crate) fn yaml_fold_end(&self, field: &Entity<EditorState>, cx: &App) -> Option<usize> {
        if !self.live_for(field.entity_id()) {
            return None;
        }
        if self.mirror_for(field).is_some() {
            let model = self.fold_model(field, cx)?;
            model.properties_label.as_ref()?;
            return model.yaml_end();
        }
        let (_, surface) = self
            .media_views()
            .find(|(_, view)| view.e == field && !view.reading)?;
        let current = surface.live.0.borrow();
        let s = current.as_ref()?;
        let f = s.folds.first()?;
        (s.projected
            && s.properties_label.is_some()
            && f.range.start_line == 0
            && f.key.0 == "---"
            && ropes_are_instances(field.read(cx).text(), &s.source))
        .then_some(f.range.end_line)
    }
}

impl Surface<'_> {
    // A folded YAML block and the form in its spacer are independent states.
    // Wait for the projection to match both the buffer and the display map.
    pub(crate) fn property_form_rows(&self, cx: &App) -> Option<usize> {
        let current = self.live.0.borrow();
        let s = current.as_ref()?;
        let editor = self.e.read(cx);
        let f = s.folds.first()?;
        if self.reading
            || !s.projected
            || s.properties_label.is_none()
            || f.range.start_line != 0
            || f.key.0 != "---"
            || !f.closed
            || !editor.display_map().is_folded_at(0)
            || editor.is_composing()
            || !ropes_are_instances(editor.text(), &s.source)
            || s.active.iter().any(|r| r.contains(&f.marker))
        {
            return None;
        }
        s.form_height()
    }

    pub(crate) fn set_property_form(&self, open: bool, cx: &mut App) -> bool {
        let Some(height) = self.property_form_rows(cx) else {
            return false;
        };
        let rows = &self.live.1.property_rows;
        if open == (rows.get() != 0) {
            return true;
        }
        if open {
            self.live.1.property_scroll.set_offset(Point::default());
        }
        self.live.1.property_collapsed.set(!open);
        rows.set(if open { height } else { 0 });
        {
            let mut current = self.live.0.borrow_mut();
            let s = current.as_mut().unwrap();
            let Some(arrow) = s.folds[0].arrow else {
                return false;
            };
            s.parts[arrow].1 = Some(if open { '▾' } else { '▸' });
        }
        self.e.update(cx, |editor, cx| editor.refresh_spacers(cx));
        true
    }
}

impl Surface<'_> {
    pub(super) fn press_fold(&self, ev: &MouseDownEvent, cx: &App) -> bool {
        let mut current = self.live.0.borrow_mut();
        let Some(s) = current.as_mut() else {
            return false;
        };
        s.fold_press = None;
        if ev.button != MouseButton::Left
            || ev.click_count != 1
            || ev.modifiers
                != (Modifiers {
                    shift: ev.modifiers.shift,
                    ..Default::default()
                })
        {
            return false;
        }
        let Some(i) = s.arrow_at(self.e.read(cx), ev.position, &self.live.1) else {
            return false;
        };
        if ev.modifiers.shift && s.folds[i].key.0 == "---" {
            return false;
        }
        s.fold_press = Some((i, ev.position, ev.modifiers.shift));
        true
    }
    pub(super) fn release_fold(
        &self,
        ev: &MouseUpEvent,
        properties: bool,
        cx: &mut Context<Desk>,
    ) -> bool {
        let mut current = self.live.0.borrow_mut();
        let Some(s) = current.as_mut() else {
            return false;
        };
        let Some((i, p, nested)) = s.fold_press.take() else {
            return false;
        };
        if ev.button != MouseButton::Left
            || ev.modifiers
                != (Modifiers {
                    shift: nested,
                    ..Default::default()
                })
            || (p.x - ev.position.x).abs() > px(3.)
            || (p.y - ev.position.y).abs() > px(3.)
            || s.arrow_at(self.e.read(cx), ev.position, &self.live.1) != Some(i)
        {
            return true;
        }
        let f = &s.folds[i];
        let row = f.range.start_line;
        if properties && f.key.0 == "---" && f.closed {
            let open = self.live.1.property_rows.get() == 0;
            drop(current);
            self.set_property_form(open, cx);
            cx.notify();
            return true;
        }
        let close = !f.closed;
        let yaml = s.yaml_end();
        drop(current);
        self.e.update(cx, |editor, cx| {
            crate::folding::set_current(editor, row, close, nested, yaml, cx);
        });
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::split_markers;
    #[test]
    fn duplicate_titles_keep_separate_choices_and_utf8_indices() {
        let src = "Ж🌱\n> [!tip]-\n> Один\n\n> [!tip]-\n> Два\n\n> [!note]\n> Три";
        let (spans, ranges) = vault::live_model(src);
        let mut parts = vault::live_projection(src, &spans);
        let folds = split_markers(src, ranges, &mut parts);
        assert_eq!(folds.len(), 2);
        assert_ne!(folds[0].key, folds[1].key);
        for f in &folds {
            let arrow = f.arrow.unwrap();
            assert_eq!(&src[parts[arrow].0.clone()], ">");
            assert_eq!(parts[arrow + 1].1, Some('✦'));
        }
        assert!(parts.windows(2).all(|p| p[0].0.end <= p[1].0.start));
        assert!(parts.iter().all(|(r, _)| src.get(r.clone()).is_some()));
    }
}
