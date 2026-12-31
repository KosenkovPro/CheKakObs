use super::*;
use ropey::{LineType, extra::esoterica::ropes_are_instances};
use std::ops::Range;

#[derive(Default)]
pub(super) struct Visit {
    last: Option<usize>,
    pending: Option<Pending>,
}
struct Pending {
    token: Arc<()>,
    _watch: Subscription,
    _activation: Subscription,
}

impl List {
    fn cancel(&mut self, id: EntityId, request: &std::sync::Weak<()>) -> bool {
        self.visits.get_mut(&id).is_some_and(|visit| {
            visit
                .pending
                .take_if(|p| request.ptr_eq(&Arc::downgrade(&p.token)))
                .is_some()
        })
    }
}

enum Destination {
    Body(usize, Range<usize>),
    Marker(Range<usize>),
}

fn resolve<'a>(
    text: &Rope,
    selected: Range<usize>,
    previous: Option<usize>,
    notes: impl Iterator<Item = &'a vault::Footnote>,
) -> vault::Result<Destination> {
    let mut fallback = None;
    for note in notes {
        if note.missing_definition {
            if note
                .uses
                .iter()
                .any(|(_, r)| r.start <= selected.start && selected.end <= r.end)
            {
                return Err("У сноски нет определения. Используйте команду «Добавить недостающее определение сноски»".into());
            }
            continue;
        }
        let begin = if note.inline {
            note.body.start
        } else {
            text.line_to_byte_idx(note.row as usize, LineType::LF)
        };
        if selected.start >= begin && selected.end <= note.body.end {
            let (_, target) = note
                .uses
                .iter()
                .find(|(_, r)| previous == Some(r.start))
                .or_else(|| note.uses.first())
                .ok_or("У сноски нет упоминаний")?;
            return Ok(Destination::Marker(target.clone()));
        }
        for (_, r) in &note.uses {
            if r.contains(&selected.start) && selected.end <= r.end {
                return Ok(Destination::Body(r.start, note.body.clone()));
            }
            // Prefer a marker starting at the caret over one ending there.
            if selected.is_empty() && r.end == selected.start {
                fallback = Some(Destination::Body(r.start, note.body.clone()));
            }
        }
    }
    fallback.ok_or_else(|| "Поместите курсор на ссылку или в текст сноски".into())
}

impl Desk {
    pub(crate) fn remember_marker(&self, id: EntityId, at: usize) {
        let mut list = self.footnote_list.borrow_mut();
        list.visits
            .retain(|key, _| self.link_source(*key).is_some());
        let visit = list.visits.entry(id).or_default();
        visit.last = Some(at);
        visit.pending = None;
    }

    pub(crate) fn visit_footnote(
        &self,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id && !t.opening)
            .ok_or("Заметка уже закрыта")?;
        let editor = tab.e.read(cx);
        if editor.is_composing() || editor.selections().len() != 1 {
            return Err("Завершите ввод и оставьте один курсор".into());
        }
        let h = w.window_handle();
        let detached = tab.popout.is_some();
        if detached && !tab.in_window(h) {
            return Err("Проверьте окно заметки".into());
        }
        let focus = w.focused(cx);
        let path = tab.n.path.clone();
        let text = editor.committed_text().clone();
        let selected = editor.selections();
        let range = editor.selected_range();
        let parsed = self
            .footnote_list
            .borrow()
            .parsed(tab, cx)
            .or_else(|| self.window_footnotes(tab, cx));
        let token = Arc::new(());
        let weak = Arc::downgrade(&token);
        let previous = {
            let original = text.clone();
            let selection = selected.clone();
            let request = weak.clone();
            let watch = cx.observe(&tab.e, move |d, e, cx| {
                let editor = e.read(cx);
                if editor.is_composing()
                    || !ropes_are_instances(&original, editor.committed_text())
                    || selection != editor.selections()
                {
                    d.footnote_list.borrow_mut().cancel(id, &request);
                }
            });
            let request = weak.clone();
            let activation = cx.observe_window_activation(w, move |d, w, _| {
                if !w.is_window_active() {
                    d.footnote_list.borrow_mut().cancel(id, &request);
                }
            });
            let mut list = self.footnote_list.borrow_mut();
            list.visits
                .retain(|key, _| self.link_source(*key).is_some());
            let visit = list.visits.entry(id).or_default();
            visit.pending = Some(Pending {
                token,
                _watch: watch,
                _activation: activation,
            });
            visit.last
        };
        cx.spawn(async move |this, cx| {
            let source = text.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    if weak.strong_count() == 0 {
                        return None;
                    }
                    let target = match parsed {
                        Some(rows) => {
                            resolve(&source, range, previous, rows.iter().map(|r| &r.note))
                        }
                        None => {
                            let notes = vault::footnote_index(&source.to_string());
                            resolve(&source, range, previous, notes.iter())
                        }
                    };
                    Some((weak, target))
                })
                .await;
            let Some((weak, result)) = result else {
                return;
            };
            // Release the observer even if the native window was closed while parsing.
            let Ok(true) = this.update(cx, |d, _| d.footnote_list.borrow_mut().cancel(id, &weak))
            else {
                return;
            };
            let _ = h.update(cx, |_, w, cx| {
                let _ = this.update(cx, |d, cx| {
                    if !w.is_window_active()
                        || w.focused(cx) != focus
                        || d.jump_busy(cx)
                        || d.rename.is_some()
                        || d.picker.is_some()
                        || d.deleting.is_some()
                    {
                        return;
                    }
                    let Some(t) = d
                        .tabs
                        .iter()
                        .find(|t| t.e.entity_id() == id && t.n.path == path && !t.opening)
                    else {
                        return;
                    };
                    if detached {
                        if !t.in_window(h) || !d.window_marker_ready(id, w, cx) {
                            return;
                        }
                    } else if d.special_view()
                        || d.preview()
                        || d.graph.is_some()
                        || !d
                            .tabs
                            .get(d.active)
                            .is_some_and(|tab| tab.e.entity_id() == id)
                    {
                        return;
                    }
                    let editor = t.e.read(cx);
                    if !ropes_are_instances(&text, editor.committed_text())
                        || selected != editor.selections()
                    {
                        return;
                    }
                    match result {
                        Ok(Destination::Body(at, body)) => {
                            d.follow_editor_marker(id, at, body, w, cx)
                        }
                        Ok(Destination::Marker(marker)) => d.reveal_editor_range(id, marker, w, cx),
                        Err(error) if detached => d.window_marker_error(error, w, cx),
                        Err(error) => d.status = error,
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Ok(())
    }
}
