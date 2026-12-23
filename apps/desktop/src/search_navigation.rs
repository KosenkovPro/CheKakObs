use super::*;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;
use std::ops::Range;

const STALE: &str = "Заметка изменилась · повторите поиск";

#[derive(Clone)]
struct Buffer {
    editor: EntityId,
    window: Option<WindowId>,
    revision: String,
    text: Rope,
}

impl Buffer {
    fn capture(t: &Tab, cx: &App) -> Self {
        Self {
            editor: t.e.entity_id(),
            window: t.popout.map(|h| h.window_id()),
            revision: t.n.rev.clone(),
            text: t.e.read(cx).text().clone(),
        }
    }

    fn current(&self, t: &Tab, cx: &App) -> bool {
        !t.opening
            && self.editor == t.e.entity_id()
            && self.window == t.popout.map(|h| h.window_id())
            && self.revision == t.n.rev
            && ropes_are_instances(&self.text, t.e.read(cx).text())
    }
}

pub(super) struct Selection {
    pub range: Range<usize>,
    pub preserve_reading: bool,
}

struct Request {
    path: String,
    hit: vault::SearchHit,
    target: Option<Buffer>,
}

struct Checked {
    note: Option<Note>,
    range: Range<usize>,
}

impl Request {
    fn check(&self, v: &Vault) -> vault::Result<Checked> {
        if let Some(target) = &self.target {
            let range = self
                .hit
                .selection_in(&target.text.to_string())
                .ok_or(STALE)?;
            if v.changed(&self.path, &target.revision) {
                return Err(STALE.into());
            }
            Ok(Checked { note: None, range })
        } else {
            // Install exactly the snapshot whose normalized bytes matched the search index.
            let note = v.read(&self.path)?;
            let range = self.hit.selection_in(&note.text).ok_or(STALE)?;
            Ok(Checked {
                note: Some(note),
                range,
            })
        }
    }

    fn apply(
        self,
        checked: vault::Result<Checked>,
        preserve_reading: bool,
        desk: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        if desk.jump_busy(cx) {
            return;
        }
        let current = desk.tabs.iter().find(|t| t.n.path == self.path);
        let same = match (&self.target, current) {
            (Some(snapshot), Some(t)) => snapshot.current(t, cx),
            (None, None) => true,
            _ => false,
        };
        if !same {
            desk.status = STALE.into();
            cx.notify();
            return;
        }
        let checked = match checked {
            Ok(c) => c,
            Err(error) => {
                desk.status = error;
                cx.notify();
                return;
            }
        };
        if let Some(t) = current
            && let Some(h) = t.popout
        {
            desk.select_window_at(h, t.e.entity_id(), Some((self.hit.row, checked.range)), cx);
        } else {
            desk.finish_jump(
                self.path,
                self.hit.row,
                Some(Selection {
                    range: checked.range,
                    preserve_reading,
                }),
                checked.note,
                w,
                cx,
            );
        }
    }
}

impl Desk {
    pub(super) fn jump_busy(&self, cx: &App) -> bool {
        self.review.is_some()
            || self.move_progress.is_some()
            || self.q.read(cx).is_composing()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
    }
    fn request_hit(&self, path: String, hit: vault::SearchHit, cx: &App) -> Request {
        Request {
            target: self
                .tabs
                .iter()
                .find(|t| t.n.path == path)
                .map(|t| Buffer::capture(t, cx)),
            path,
            hit,
        }
    }

    pub(super) fn open_hit(
        &mut self,
        path: String,
        hit: vault::SearchHit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_checked_hit(path, hit, false, w, cx)
    }
    pub(super) fn open_checked_hit(
        &mut self,
        path: String,
        hit: vault::SearchHit,
        preserve_reading: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_hit = None;
        if self.jump_busy(cx) {
            return;
        }
        if !self.v.contains_note(&path) {
            self.action(Cmd::Open(path), w, cx);
            return;
        }
        if self.tabs.iter().any(|t| t.n.path == path && t.opening) {
            self.status = "Дождитесь открытия окна редактора".into();
            cx.notify();
            return;
        }
        let request = self.request_hit(path, hit, cx);
        let vault = self.v.clone();
        let task = cx.background_executor().spawn(async move {
            let checked = request.check(&vault);
            (request, checked)
        });
        #[cfg(all(test, windows))]
        smoke::hit_latency::stage(0);
        self.defer_hit(task, w, cx, move |(request, checked), s, w, cx| {
            request.apply(checked, preserve_reading, s, w, cx);
            #[cfg(all(test, windows))]
            smoke::hit_latency::stage(2);
        });
    }

    pub(super) fn defer_hit<T: 'static>(
        &mut self,
        task: Task<T>,
        w: &Window,
        cx: &mut Context<Self>,
        apply: impl FnOnce(T, &mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) {
        let query = self.query_id;
        let owner = w.window_handle();
        let focus = w.focused(cx);
        let origin = self
            .tabs
            .get(self.active)
            .map(|t| (Buffer::capture(t, cx), t.e.read(cx).selections()));
        let source = Arc::downgrade(&self.v);
        let side = self.split.as_ref().map(|p| p.state.second_active);
        self.pending_hit = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            #[cfg(all(test, windows))]
            smoke::hit_latency::stage(1);
            let _ = owner.update(cx, |_, w, cx| {
                let _ = this.update(cx, |s, cx| {
                    if let Some(done) = s.pending_hit.take() {
                        done.detach();
                    }
                    let unchanged = match (origin, s.tabs.get(s.active)) {
                        (Some((before, selections)), Some(t)) => {
                            before.current(t, cx) && selections == t.e.read(cx).selections()
                        }
                        (None, None) => true,
                        _ => false,
                    };
                    if unchanged
                        && !s.jump_busy(cx)
                        && side == s.split.as_ref().map(|p| p.state.second_active)
                        && s.query_id == query
                        && focus == w.focused(cx)
                        && source.ptr_eq(&Arc::downgrade(&s.v))
                    {
                        apply(result, s, w, cx);
                    }
                });
            });
        }));
    }

    #[cfg(all(test, windows))]
    pub(super) fn search_jump(
        &mut self,
        path: String,
        row: u32,
        hit: Option<&vault::SearchHit>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.jump_busy(cx) {
            return;
        }
        if let Some(hit) = hit {
            let request = self.request_hit(path, hit.clone(), cx);
            let checked = request.check(&self.v);
            request.apply(checked, false, self, w, cx);
        } else {
            self.finish_jump(path, row, None, None, w, cx)
        }
    }
}
