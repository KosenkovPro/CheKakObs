use super::*;
use std::{cell::Cell, rc::Rc};

/// None means no reading selection. An unavailable projection must not
/// silently display the full document count instead.
type Projection = (Arc<String>, usize);
pub(crate) type Sample = Option<Result<Projection, ()>>;

struct Pending {
    text: Arc<String>,
    fragments: usize,
    result: Rc<Cell<Option<Counts>>>,
    _job: Task<()>,
}

#[derive(Default)]
pub(crate) struct ReadingCount {
    selected: bool,
    pending: Option<Pending>,
}

impl ReadingCount {
    pub(crate) fn sample(
        &self,
        desk: &Desk,
        selection: &reading::selection::Selection,
        page: &Arc<vault::ReadingSources>,
        rows: &[vault::ReadingLine],
        ready: bool,
    ) -> Sample {
        if !selection.active(page) {
            return None;
        }
        if !ready || selection.dragging() {
            return Some(Err(()));
        }
        let previous = self.pending.as_ref().map(|job| &job.text);
        let mut matched = 0usize;
        let mut changed = None::<String>;
        let valid = selection.visit_text(page, rows, &desk.selection_hidden(rows), |part| {
            if part.is_empty() {
                return Some(());
            }
            // Compare borrowed slices so scrolling a large selection does
            // not allocate another copy. Never reuse by coordinates alone:
            // folds and rendered embeds can change in place.
            if changed.is_none()
                && let Some(old) = previous
                && old.as_bytes()[matched..].starts_with(part.as_bytes())
            {
                matched += part.len();
                return Some(());
            }
            let text = changed.get_or_insert_with(String::new);
            text.try_reserve(matched.checked_add(part.len())?).ok()?;
            if matched > 0 {
                text.push_str(previous?.get(..matched)?);
                matched = 0;
            }
            text.push_str(part);
            Some(())
        });
        if valid.is_none() {
            return Some(Err(()));
        }
        let text = match changed {
            Some(text) => Arc::new(text),
            None if matched == 0 => return Some(Err(())),
            None => {
                let old = previous?;
                if old.len() == matched {
                    old.clone()
                } else {
                    Arc::new(old[..matched].to_owned())
                }
            }
        };
        Some(Ok((text, selection.fragment_count(page))))
    }

    pub(crate) fn sync<V: 'static>(&mut self, sample: Sample, cx: &mut Context<V>) {
        self.selected = sample.is_some();
        let Some(Ok((text, fragments))) = sample else {
            self.pending = None;
            return;
        };
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.fragments == fragments && Arc::ptr_eq(&p.text, &text))
        {
            return;
        }
        let input = text.clone();
        let result = Rc::new(Cell::new(None));
        let output = result.clone();
        let job = cx.spawn(async move |owner, cx| {
            let counts = cx
                .background_executor()
                .spawn(async move {
                    let mut counts = Counts::fragment(&input);
                    // Clipboard separators between independent selections
                    // are not selected characters in the original document.
                    let added = fragments.saturating_sub(1);
                    counts.utf16 = counts.utf16.saturating_sub(added);
                    counts.graphemes = counts.graphemes.saturating_sub(added);
                    counts
                })
                .await;
            // Each projection owns a separate result slot.
            output.set(Some(counts));
            let _ = owner.update(cx, |_, cx| cx.notify());
        });
        self.pending = Some(Pending {
            text,
            fragments,
            result,
            _job: job,
        });
    }

    pub(crate) fn selected(&self) -> bool {
        self.selected
    }

    pub(crate) fn label(&self, lang: vault::UiLanguage, compact: bool) -> impl IntoElement + use<> {
        count_view(
            self.pending.as_ref().and_then(|p| p.result.get()),
            self.pending.as_ref().map_or(0, |p| p.fragments),
            lang,
            compact,
        )
    }

    pub(crate) fn snapshot(&self, sample: &Result<Projection, ()>) -> Option<serde_json::Value> {
        let pending = self.pending.as_ref()?;
        let (text, fragments) = sample.as_ref().ok()?;
        if pending.fragments != *fragments || !Arc::ptr_eq(&pending.text, text) {
            return None;
        }
        let counts = pending.result.get()?;
        Some(
            serde_json::json!({"words":counts.words,"utf16":counts.utf16,
            "graphemes":counts.graphemes,"selectedFragments":pending.fragments,"rendered":true}),
        )
    }
}

impl Desk {
    pub(crate) fn reading_sample(&self, t: &Tab, cx: &App) -> Sample {
        self.reading_count.sample(
            self,
            &self.reader_selection,
            &self.embeds.sources,
            &self.page,
            self.embeds.media_ready(t, cx),
        )
    }
}
