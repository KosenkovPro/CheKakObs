use super::*;
use gpui_component::input::InputEvent;
use std::ops::Range;
use vault::Counts;

pub(crate) fn counts_visible(width: Pixels) -> bool {
    width >= px(420.)
}

pub(crate) fn counts_compact(width: Pixels) -> bool {
    width < px(820.)
}

pub(super) struct Counter {
    revision: String,
    source: gpui_component::input::Rope,
    selection: Vec<Range<usize>>,
    pub(super) result: Option<Counts>,
    _job: Task<()>,
}

fn ranges(editor: &EditorState) -> Vec<Range<usize>> {
    let mut selected: Vec<_> = editor
        .selections()
        .into_iter()
        .map(|(r, _)| r)
        .filter(|r| !r.is_empty())
        .collect();
    // The primary selection is first, even when it is last in the text.
    // Switching the primary caret must not restart the background job.
    selected.sort_unstable_by_key(|r| r.start);
    selected
}

pub(super) fn observe(editor: &Entity<EditorState>, cx: &mut Context<Desk>) {
    cx.subscribe(editor, |s, e, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change)
            && let Some(t) = s.tabs.iter_mut().find(|t| t.e == e)
        {
            t.counts = None;
            t.window_selection = None;
            t.save_cache = Default::default();
            if matches!(
                s.status.strip_prefix(&t.n.path),
                Some(" · сохранено" | " · saved")
            ) && e.read(cx).committed_text() != t.n.text.as_str()
            {
                s.status.clear();
                cx.notify();
            }
            if Arc::weak_count(&s.quick_alias_epoch) != 0 {
                s.quick_alias_epoch = Arc::default();
                cx.notify();
            }
            s.autosave
                .edited(e.read(cx).text().len(), std::time::Instant::now());
            s.wiki.edited(t.popout, e.entity_id(), e.read(cx).text());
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
    let observe_cursor = |e: &EditorState| (e.cursor(), e.selection_summary(), e.is_composing());
    let mut previous_cursor = observe_cursor(editor.read(cx));
    let mut previous_selection = None;
    let mut previous_error = None;
    cx.observe(editor, move |s, e, cx| {
        let error = e.read(cx).search_session().matcher.replacement_error();
        if previous_error.as_deref() != error {
            previous_error = error.map(str::to_owned);
            cx.notify();
        }
        let cursor = observe_cursor(e.read(cx));
        if cursor != previous_cursor {
            previous_cursor = cursor;
            if s.appearance.status
                && (s.tabs.iter().any(|t| t.e == e && t.popout.is_some())
                    || (!s.preview() && s.tabs.get(s.active).is_some_and(|t| t.e == e)))
            {
                cx.notify();
            }
        }
        if s.wiki.popup.is_some() || s.wiki.windows.values().any(|slot| slot.popup.is_some()) {
            cx.notify()
        }
        // A hidden editor can retain its selection in reading mode. Compare
        // changes to the editor itself, not the whole-note counter in that view.
        if !s.workspace.words || !s.appearance.status {
            previous_selection = None;
        } else {
            let next = ranges(e.read(cx));
            if previous_selection.as_ref() != Some(&next) {
                previous_selection = Some(next);
                if s.tabs.iter().any(|t| t.e == e && t.popout.is_some())
                    || (!s.preview()
                        && s.graph.is_none()
                        && s.tabs.get(s.active).is_some_and(|t| t.e == e))
                {
                    cx.notify();
                }
            }
        }
    })
    .detach();
}

impl Tab {
    pub(super) fn update_counts(&mut self, preview: bool, cx: &mut Context<Desk>) {
        let editor = self.e.read(cx);
        let selection = if preview { vec![] } else { ranges(editor) };
        self.schedule_count(selection, false, cx)
    }

    // A linked reading view needs the entire note even when the editor in
    // another window has a selection. Share the total, isolate the selection.
    pub(super) fn update_window_counts(&mut self, reading: bool, cx: &mut Context<Desk>) {
        let selection = if reading {
            Vec::new()
        } else {
            ranges(self.e.read(cx))
        };
        if selection.is_empty() {
            self.window_selection = None;
            self.update_counts(true, cx);
        } else {
            self.schedule_count(selection, true, cx);
        }
    }

    fn schedule_count(
        &mut self,
        selection: Vec<Range<usize>>,
        window: bool,
        cx: &mut Context<Desk>,
    ) {
        let slot = if window {
            &mut self.window_selection
        } else {
            &mut self.counts
        };
        let id = self.e.entity_id();
        schedule(
            slot,
            &self.e,
            &self.n.rev,
            selection,
            cx,
            move |s, cx, result| {
                if let Some(t) = s.tabs.iter_mut().find(|t| t.e.entity_id() == id)
                    && let Some(c) = (if window {
                        &mut t.window_selection
                    } else {
                        &mut t.counts
                    })
                    && ropey::extra::esoterica::ropes_are_instances(t.e.read(cx).text(), &c.source)
                {
                    c.result = Some(result);
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn status_counts(&self, lang: vault::UiLanguage, compact: bool) -> impl IntoElement {
        count_label(self.counts.as_ref(), lang, compact)
    }

    pub(super) fn window_counts(&self, lang: vault::UiLanguage, compact: bool) -> impl IntoElement {
        count_label(
            self.window_selection.as_ref().or(self.counts.as_ref()),
            lang,
            compact,
        )
    }
}

fn count_label(
    counter: Option<&Counter>,
    lang: vault::UiLanguage,
    compact: bool,
) -> impl IntoElement + use<> {
    count_view(
        counter.and_then(|c| c.result),
        counter.map_or(0, |c| c.selection.len()),
        lang,
        compact,
    )
}

fn count_view(
    result: Option<Counts>,
    fragments: usize,
    lang: vault::UiLanguage,
    compact: bool,
) -> impl IntoElement + use<> {
    let mut status = div().id("word-count").flex().flex_none().px_2();
    if let Some(c) = result {
        let label = if fragments == 0 {
            ""
        } else {
            lang.text("Выделено · ", "Selection · ")
        };
        let mut tip = format!(
            "{} {} · {} {}",
            lang.text("Графемы", "Graphemes"),
            c.graphemes,
            lang.text("Символы UTF-16", "UTF-16 units"),
            c.utf16
        );
        if fragments > 1 {
            tip.push_str(&format!(
                " · {} {}",
                lang.text("Фрагментов", "Selections"),
                fragments
            ));
        }
        let full = format!(
            "{label}{} {}    {} {}",
            lang.text("Слов", "Words"),
            c.words,
            lang.text("Символов", "Characters"),
            c.utf16
        );
        let visible = if compact {
            tip = format!("{full} · {tip}");
            let prefix = if fragments == 0 {
                ""
            } else {
                lang.text("Выд. ", "Sel. ")
            };
            format!("{prefix}{} / {}", c.words, c.utf16)
        } else {
            full.clone()
        };
        status = status
            .aria_label(full)
            .child(
                div()
                    .when(compact, |d| d.max_w(px(160.)).truncate())
                    .child(visible),
            )
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx));
    }
    status
}

fn schedule<V: 'static>(
    slot: &mut Option<Counter>,
    entity: &Entity<EditorState>,
    revision: &str,
    selection: Vec<Range<usize>>,
    cx: &mut Context<V>,
    deliver: impl FnOnce(&mut V, &mut Context<V>, Counts) + 'static,
) {
    let editor = entity.read(cx);
    if editor.is_composing() {
        *slot = None;
        return;
    }
    if slot.as_ref().is_some_and(|c| {
        c.selection == selection
            && c.revision == revision
            && ropey::extra::esoterica::ropes_are_instances(editor.text(), &c.source)
    }) {
        return;
    }
    let text = editor.text().clone();
    let source = text.clone();
    let selected = selection.clone();
    // Dropping the previous task cancels delivery for an obsolete buffer or selection.
    let job = cx.spawn(async move |desk, cx| {
        let size = if selected.is_empty() {
            text.len()
        } else {
            selected.iter().map(Range::len).sum()
        };
        if let Some(delay) = live::analysis_delay(size) {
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
        let _ = desk.update(cx, |s, cx| deliver(s, cx, result));
    });
    *slot = Some(Counter {
        source,
        revision: revision.to_owned(),
        selection,
        result: None,
        _job: job,
    });
}

#[derive(Default)]
pub(super) struct LinkedStatus {
    watcher: Option<(EntityId, Subscription)>,
    counter: Option<Counter>,
}

impl Counter {
    pub(super) fn snapshot(
        &self,
        editor: &EditorState,
        revision: &str,
        reading: bool,
    ) -> Option<serde_json::Value> {
        let result = self.result?;
        if self.revision != revision
            || !ropey::extra::esoterica::ropes_are_instances(editor.text(), &self.source)
            || (if reading {
                !self.selection.is_empty()
            } else {
                ranges(editor) != self.selection
            })
        {
            return None;
        }
        Some(
            serde_json::json!({"words":result.words,"utf16":result.utf16,"graphemes":result.graphemes,"selectedFragments":self.selection.len()}),
        )
    }
}
impl LinkedStatus {
    pub(super) fn snapshot(
        &self,
        editor: &Entity<EditorState>,
        revision: &str,
        cx: &App,
    ) -> Option<serde_json::Value> {
        if self.watcher.as_ref()?.0 != editor.entity_id() {
            return None;
        }
        self.counter
            .as_ref()?
            .snapshot(editor.read(cx), revision, false)
    }

    pub(super) fn label(&self, lang: vault::UiLanguage, compact: bool) -> impl IntoElement + use<> {
        count_label(self.counter.as_ref(), lang, compact)
    }

    // Mirrors have their own selections, even if they share the same writer.
    // Bind both the subscription and the pending job to the displaying window.
    pub(super) fn sync<V: 'static>(
        &mut self,
        source: Option<(&Entity<EditorState>, &str)>,
        words: bool,
        status: fn(&mut V) -> &mut Self,
        cx: &mut Context<V>,
    ) {
        let Some((editor, revision)) = source else {
            *self = Self::default();
            return;
        };
        let id = editor.entity_id();
        if self.watcher.as_ref().is_none_or(|(old, _)| *old != id) {
            self.counter = None;
            let key = |e: &EditorState| (e.cursor(), e.selection_summary(), e.is_composing());
            let mut cursor = key(editor.read(cx));
            let mut selection = ranges(editor.read(cx));
            let watch = cx.observe(editor, move |_, e, cx| {
                let now = e.read(cx);
                let next = ranges(now);
                if cursor != key(now) || selection != next {
                    cursor = key(now);
                    selection = next;
                    cx.notify();
                }
            });
            self.watcher = Some((id, watch));
        }
        if !words {
            self.counter = None;
            return;
        }
        let current = editor.downgrade();
        schedule(
            &mut self.counter,
            editor,
            revision,
            ranges(editor.read(cx)),
            cx,
            move |view, cx, result| {
                let state = status(view);
                if state
                    .watcher
                    .as_ref()
                    .is_some_and(|(active, _)| *active == id)
                    && let Some(c) = &mut state.counter
                    && let Some(editor) = current.upgrade()
                    && ropey::extra::esoterica::ropes_are_instances(
                        editor.read(cx).text(),
                        &c.source,
                    )
                {
                    c.result = Some(result);
                    cx.notify();
                }
            },
        );
    }
}

impl Desk {
    pub(super) fn update_linked_status(&mut self, cx: &mut Context<Self>) {
        let mirror = self.selected_link(false).and_then(|l| l.editor());
        let source = self.visible_note().filter(|t| {
            self.appearance.status
                && self.workspace.outgoing
                && (t.popout.is_none() || self.selected_link(false).is_some())
        });
        let sample = source.and_then(|t| LinkInput::capture(t, mirror.as_ref(), cx));
        self.sidebar
            .outgoing_count
            .sync(sample, |d| &mut d.sidebar.outgoing_count, cx);
        let source = self
            .selected_link(false)
            .filter(|_| self.appearance.status && self.graph.is_none())
            .and_then(|l| Some((l.editor()?, self.link_source(l.source)?.n.rev.clone())));
        self.sidebar.linked_status.sync(
            source
                .as_ref()
                .map(|(editor, revision)| (editor, revision.as_str())),
            self.workspace.words,
            |desk| &mut desk.sidebar.linked_status,
            cx,
        );
    }
    pub(super) fn linked_counts(&self, compact: bool) -> impl IntoElement + use<> {
        self.sidebar
            .linked_status
            .label(self.appearance.language, compact)
    }
}

mod reading_count;
pub(crate) use reading_count::ReadingCount;

// Count the complete committed text independently of selection, word-count
// settings and the outgoing panel's filters or pinned source.
#[derive(Default)]
pub(super) struct OutgoingCount {
    current: Option<LinkSample>,
}

pub(super) struct LinkInput {
    editor: Entity<EditorState>,
    saved: Option<usize>,
}

impl LinkInput {
    pub(super) fn capture(
        tab: &Tab,
        mirror: Option<&Entity<EditorState>>,
        cx: &App,
    ) -> Option<Self> {
        if tab.opening {
            return None;
        }
        let editor = mirror.unwrap_or(&tab.e);
        // A mirror can lag behind its writer. Only reuse the saved total
        // when they share the very same committed buffer.
        let same = editor == &tab.e
            || ropey::extra::esoterica::ropes_are_instances(
                editor.read(cx).committed_text(),
                tab.e.read(cx).committed_text(),
            );
        let saved = (same && !tab.committed_dirty(cx)).then_some(tab.n.links.len());
        Some(Self {
            editor: editor.clone(),
            saved,
        })
    }
}

struct LinkSample {
    editor: EntityId,
    text: gpui_component::input::Rope,
    count: Option<usize>,
    _job: Option<Task<()>>,
    _watch: Subscription,
}

impl OutgoingCount {
    pub(super) fn get(&self, editor: &EditorState) -> Option<usize> {
        let sample = self.current.as_ref()?;
        ropey::extra::esoterica::ropes_are_instances(editor.committed_text(), &sample.text)
            .then_some(sample.count)
            .flatten()
    }

    pub(super) fn badge(&self, editor: &EditorState) -> String {
        self.get(editor)
            .map_or_else(|| "…".into(), |n| n.to_string())
    }

    pub(super) fn sync<V: 'static>(
        &mut self,
        source: Option<LinkInput>,
        slot: fn(&mut V) -> &mut Self,
        cx: &mut Context<V>,
    ) {
        let Some(LinkInput { editor, saved }) = source else {
            self.current = None;
            return;
        };
        let text = editor.read(cx).committed_text();
        if self.current.as_ref().is_some_and(|s| {
            s.editor == editor.entity_id()
                && ropey::extra::esoterica::ropes_are_instances(text, &s.text)
        }) {
            return;
        }
        let text = text.clone();
        let observed = text.clone();
        let watch = cx.observe(&editor, move |_, editor, cx| {
            if !ropey::extra::esoterica::ropes_are_instances(
                editor.read(cx).committed_text(),
                &observed,
            ) {
                cx.notify();
            }
        });
        let job = saved.is_none().then(|| {
            let buffer = text.clone();
            let id = editor.entity_id();
            cx.spawn(async move |owner, cx| {
                let executor = cx.background_executor();
                executor
                    .timer(
                        live::analysis_delay(buffer.len())
                            .unwrap_or(std::time::Duration::from_millis(45)),
                    )
                    .await;
                let (buffer, count) = executor
                    .spawn(async move {
                        let count = vault::link_count(&buffer.to_string());
                        (buffer, count)
                    })
                    .await;
                let _ = owner.update(cx, |view, cx| {
                    if let Some(sample) = &mut slot(view).current
                        && sample.editor == id
                        && ropey::extra::esoterica::ropes_are_instances(&sample.text, &buffer)
                    {
                        sample.count = Some(count);
                        cx.notify();
                    }
                });
            })
        });
        self.current = Some(LinkSample {
            editor: editor.entity_id(),
            text,
            count: saved,
            _job: job,
            _watch: watch,
        });
    }
}
