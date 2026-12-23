use super::*;
use gpui_component::input::InputEvent;
use std::ops::Range;
use vault::Counts;

pub(super) struct Counter {
    revision: String,
    selection: Vec<Range<usize>>,
    pub(super) result: Option<Counts>,
    _job: Task<()>,
}

fn ranges(editor: &EditorState) -> Vec<Range<usize>> {
    editor
        .selections()
        .into_iter()
        .map(|(r, _)| r)
        .filter(|r| !r.is_empty())
        .collect()
}

pub(super) fn observe(editor: &Entity<EditorState>, cx: &mut Context<Desk>) {
    cx.subscribe(editor, |s, e, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change)
            && let Some(t) = s.tabs.iter_mut().find(|t| t.e == e)
        {
            t.counts = None;
            s.autosave
                .edited(e.read(cx).text().len(), std::time::Instant::now());
            s.wiki.dirty = Some(e.entity_id());
            s.preview_draft(&e, cx);
            if s.workspace.words
                || s.split.is_some()
                || s.tabs.iter().any(|t| t.popout.is_some())
                || s.tabs.get(s.active).is_some_and(|t| t.e == e)
            {
                cx.notify();
            }
        }
    })
    .detach();
    cx.observe(editor, |s, e, cx| {
        if s.wiki.popup.is_some() {
            cx.notify()
        }
        if s.workspace.words
            && !s.preview()
            && s.graph.is_none()
            && let Some(t) = s.tabs.get(s.active)
            && t.e == e
            && let Some(c) = &t.counts
            && c.selection != ranges(e.read(cx))
        {
            cx.notify();
        }
    })
    .detach();
}

impl Tab {
    pub(super) fn update_counts(&mut self, preview: bool, cx: &mut Context<Desk>) {
        let editor = self.e.read(cx);
        let selection = if preview { vec![] } else { ranges(editor) };
        if self
            .counts
            .as_ref()
            .is_some_and(|c| c.selection == selection && c.revision == self.n.rev)
        {
            return;
        }
        let text = editor.text().clone();
        let selected = selection.clone();
        let id = self.e.entity_id();
        // Dropping the previous task cancels delivery for an obsolete buffer or selection.
        let job = cx.spawn(async move |desk, cx| {
            if selected.is_empty()
                && let Some(delay) = live::analysis_delay(text.len())
            {
                cx.background_executor().timer(delay).await;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    if selected.is_empty() {
                        return Counts::note(&text.to_string());
                    }
                    let mut total = Counts::default();
                    for r in selected {
                        if let Ok(part) = text.try_slice(r) {
                            let c = Counts::fragment(&part.to_string());
                            total.words += c.words;
                            total.utf16 += c.utf16;
                            total.graphemes += c.graphemes;
                        }
                    }
                    total
                })
                .await;
            let _ = desk.update(cx, |s, cx| {
                if let Some(t) = s.tabs.iter_mut().find(|t| t.e.entity_id() == id)
                    && let Some(c) = &mut t.counts
                {
                    c.result = Some(result);
                    cx.notify();
                }
            });
        });
        self.counts = Some(words::Counter {
            revision: self.n.rev.clone(),
            selection,
            result: None,
            _job: job,
        });
    }

    pub(super) fn status_counts(&self, mode: &str, enabled: bool) -> impl IntoElement {
        let mut status = div()
            .id("word-count")
            .flex()
            .flex_none()
            .gap_3()
            .child(mode.to_owned());
        if enabled
            && let Some(counter) = &self.counts
            && let Some(c) = counter.result
        {
            let label = if counter.selection.is_empty() {
                ""
            } else {
                "Выделено · "
            };
            let tip = format!("Графемы {} · Символы UTF-16 {}", c.graphemes, c.utf16);
            status = status
                .child(format!("{label}Слов {}    Символов {}", c.words, c.utf16))
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                });
        }
        status
    }
}
