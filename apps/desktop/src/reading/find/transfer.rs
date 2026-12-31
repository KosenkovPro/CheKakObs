use super::*;
use ropey::{LineType, Rope};
use std::cell::RefCell;
use std::rc::Rc;

// A rendered paragraph may span several source rows. Count matches inside
// that span instead of assuming the document has the same number in both modes.
struct Pending {
    text: Rope,
    hits: Rc<Vec<Range<usize>>>,
    current: usize,
    line: usize,
}

#[derive(Default)]
pub(super) struct Positions {
    pending: RefCell<Option<Pending>>,
    row: Cell<Option<(usize, usize, usize)>>,
    anchor: Cell<Option<(usize, usize, usize)>>,
    mapped: Cell<Option<usize>>,
    exact: Cell<Option<(usize, usize)>>,
    exact_index: Cell<Option<usize>>,
}

impl Positions {
    pub(super) fn pending_range(&self) -> Option<Range<usize>> {
        let pending = self.pending.borrow();
        let p = pending.as_ref()?;
        p.hits.get(p.current).cloned()
    }
    pub(super) fn map_property(&self, index: usize) {
        self.mapped.set(Some(index));
    }
    pub(super) fn begin(&self) {
        self.row.set(None);
        self.anchor.set(None);
        self.mapped.set(None);
        self.exact.set(None);
        self.exact_index.set(None);
    }

    pub(super) fn record(
        &self,
        line: &vault::ReadingLine,
        shown: Range<usize>,
        index: usize,
        selected: bool,
    ) {
        if line.depth != 0 || line.origin.is_none() {
            return;
        }
        let pending = self.pending_range();
        if !selected && pending.is_none() {
            return;
        }
        let Some(range) = line.literal_source(shown) else {
            return;
        };
        if selected {
            self.exact.set(Some((range.start, range.end)));
        }
        if pending.as_ref() == Some(&range) {
            self.exact_index.set(Some(index));
        }
    }

    fn finish_row(&self, f: &Find) {
        let Some((first, last, start)) = self.row.take() else {
            return;
        };
        let end = f.count.get();
        if start >= end {
            return;
        }
        let current = f.selected.get();
        if (start..end).contains(&current) {
            self.anchor.set(Some((first, last, current - start)));
        }
        if let Some(pending) = self.pending.borrow().as_ref()
            && (first..=last).contains(&pending.line)
        {
            let at = pending.text.line_to_byte_idx(first, LineType::LF);
            let before = pending.hits.partition_point(|hit| hit.start < at);
            let ordinal = pending.current.saturating_sub(before);
            self.mapped.set(Some((start + ordinal).min(end - 1)));
        }
    }

    pub(super) fn finish(&self, f: &Find, ready: bool) -> bool {
        self.finish_row(f);
        if !ready || self.pending.take().is_none() {
            return false;
        }
        let Some(index) = self.exact_index.get().or(self.mapped.get()) else {
            return false;
        };
        f.selected.set(index);
        true
    }

    pub(super) fn describe(&self) -> Option<serde_json::Value> {
        let (first, last, ordinal) = self.anchor.get()?;
        let source = self
            .exact
            .get()
            .map(|(start, end)| serde_json::json!({"startByte":start,"endByte":end}));
        Some(
            serde_json::json!({"sourceLine":first+1,"lastSourceLine":last+1,"occurrence":ordinal+1,"source":source}),
        )
    }
}

impl Find {
    pub(crate) fn track_row(&self, index: usize, line: &vault::ReadingLine) {
        self.results.track_row(index, line);
        if self.pattern.is_none() {
            return;
        }
        self.transfer.finish_row(self);
        // Embeds belong to other files. Never route a hit there into the host buffer.
        if line.depth == 0 && line.origin.is_some() {
            self.transfer.row.set(Some((
                line.source_row as usize,
                line.layout.last_source_row.unwrap_or(line.source_row) as usize,
                self.count.get(),
            )));
        }
    }
}

pub(crate) trait Transfer: Host {
    fn enter_reading_search(
        &mut self,
        editor: &Entity<EditorState>,
        scroll: Viewport,
        back: FocusHandle,
        lang: vault::UiLanguage,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = editor.read(cx);
        let session = field.search_session();
        if !session.open
            || field.is_composing()
            || session
                .matcher
                .selection_scope()
                .is_some_and(|s| !session.matcher.body_only() || s.is_empty())
        {
            return;
        }
        let selected = session.matcher.current();
        let state = vault::ReadingSearch {
            query: session.query.clone(),
            sensitive: !session.case_insensitive,
            whole: session.is_whole_word(),
            body_only: session.matcher.body_only(),
            selected: selected.unwrap_or(0),
        };
        if !state.valid() {
            return;
        }
        let pending = selected.and_then(|current| {
            let hits = session.matcher.matched_ranges();
            let text = field.text().clone();
            let at = hits.get(current)?.start;
            if at >= text.len() {
                return None;
            }
            let line = text.byte_to_line_idx(at, LineType::LF);
            Some(Pending {
                text,
                hits,
                current,
                line,
            })
        });
        let owner = editor.entity_id();
        self.install_find(owner, scroll, back, lang, Some(&state), w, cx);
        if let Some(f) = self.find_slot(owner) {
            f.transfer.pending.replace(pending);
            f.reveal.set(false);
        }
        editor.update(cx, |field, cx| field.close_search(cx));
    }

    fn leave_reading_search(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let id = editor.entity_id();
        let slot = self.find_slot(id);
        if !slot.as_ref().is_some_and(|f| f.owner == id) {
            return;
        }
        let Some(f) = slot.take() else { return };
        let Some(state) = f.snapshot(cx) else { return };
        let source = if f.awaiting_frame.get() {
            None
        } else {
            f.transfer.anchor.get()
        };
        let exact = if f.awaiting_frame.get() {
            None
        } else {
            f.properties
                .source_range()
                .or_else(|| f.transfer.exact.get().map(|(start, end)| start..end))
        };
        editor.update(cx, |field, cx| {
            field.resume_literal_search(
                state.query,
                !state.sensitive,
                state.whole,
                state.body_only,
                state.selected,
                source,
                exact,
                cx,
            );
        });
    }
}
impl<T: Host> Transfer for T {}
