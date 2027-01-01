use super::*;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;
use std::ops::Range;

const STALE: &str = "Заметка изменилась · повторите поиск";

pub(crate) enum ResultOrigin {
    Search(Option<PaneTarget>, std::sync::Weak<()>),
    Backlink(Option<EntityId>, Arc<()>),
    Direct(Option<PaneTarget>, bool),
}

impl ResultOrigin {
    pub(crate) fn pane(&self) -> Option<PaneTarget> {
        match self {
            Self::Search(pane, _) | Self::Direct(pane, _) => *pane,
            Self::Backlink(..) => None,
        }
    }

    pub(crate) fn current(&self, desk: &mut Desk, cx: &App) -> bool {
        match self {
            Self::Search(_, version) => desk.workspace.search_enabled && version.strong_count() > 0,
            Self::Backlink(owner, stamp) => desk.backlink_current(*owner, stamp, cx),
            Self::Direct(_, search) => !*search || desk.workspace.search_enabled,
        }
    }
}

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

// The visible mirror owns its selection even when the writer is in another
// window. A late search response must never move a different mirror.
struct MirrorOrigin {
    serial: u64,
    writer: Buffer,
    editor: EntityId,
    text: Rope,
    selections: Vec<(Range<usize>, bool)>,
}

impl MirrorOrigin {
    fn capture(d: &Desk, cx: &App) -> Option<Self> {
        let link = d.selected_link(false)?;
        let t = d.link_source(link.source)?;
        let editor = link.editor()?;
        let e = editor.read(cx);
        Some(Self {
            serial: link.visit_id,
            writer: Buffer::capture(t, cx),
            editor: editor.entity_id(),
            text: e.text().clone(),
            selections: e.selections(),
        })
    }

    fn current(&self, d: &Desk, cx: &App) -> bool {
        let Some(link) = d.selected_link(false) else {
            return false;
        };
        let Some(editor) = link.editor() else {
            return false;
        };
        self.serial == link.visit_id
            && self.editor == editor.entity_id()
            && d.link_source(link.source)
                .is_some_and(|t| self.writer.current(t, cx))
            && ropes_are_instances(&self.text, editor.read(cx).text())
            && self.selections == editor.read(cx).selections()
    }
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

pub(crate) enum Destination {
    Existing(EntityId),
    Fresh(Note),
}
pub(crate) struct WindowHit {
    request: Request,
    result: vault::Result<Checked>,
}
impl WindowHit {
    pub(crate) fn start(d: &Desk, path: String, hit: vault::SearchHit, cx: &App) -> Task<Self> {
        let target = d
            .tabs
            .iter()
            .chain(d.linked_sources.values())
            .find(|t| t.n.path == path)
            .map(|t| Buffer::capture(t, cx));
        let request = Request { path, hit, target };
        let vault = d.v.clone();
        cx.background_executor().spawn(async move {
            let result = request.check(&vault);
            Self { request, result }
        })
    }

    pub(crate) fn resolve(self, d: &Desk, cx: &App) -> vault::Result<(Destination, Range<usize>)> {
        d.check_open_file(&self.request.path)?;
        let checked = self.result?;
        let current = d
            .tabs
            .iter()
            .chain(d.linked_sources.values())
            .find(|t| t.n.path == self.request.path);
        let target = match (self.request.target, current, checked.note) {
            (Some(snapshot), Some(t), None) if snapshot.current(t, cx) && t.conflict.is_none() => {
                Destination::Existing(t.e.entity_id())
            }
            (None, None, Some(note)) if d.v.contains_note(&note.path) => Destination::Fresh(note),
            _ => return Err(STALE.into()),
        };
        Ok((target, checked.range))
    }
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
        let current = desk.hit_target(&self.path);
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
        if let Some(link) = desk
            .selected_link(false)
            .filter(|l| l.path(desk) == self.path)
        {
            let owner = link.source;
            let Ok((_, editor)) = desk.linked_input(link, cx) else {
                desk.status = STALE.into();
                cx.notify();
                return;
            };
            if editor.read(cx).selections() != [(checked.range.clone(), false)]
                && let Some(origin) = desk.visit(cx)
            {
                desk.back.push(origin);
                desk.ahead.clear();
            }
            desk.reveal_link_range(owner, checked.range, w, cx);
            cx.notify();
        } else if let Some(t) = current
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
    fn hit_target(&self, path: &str) -> Option<&Tab> {
        if let Some(link) = self.selected_link(false).filter(|l| l.path(self) == path) {
            return self.link_source(link.source);
        }
        self.tabs.iter().find(|t| t.n.path == path)
    }

    fn request_hit(&self, path: String, hit: vault::SearchHit, cx: &App) -> Request {
        Request {
            target: self.hit_target(&path).map(|t| Buffer::capture(t, cx)),
            path,
            hit,
        }
    }

    pub(crate) fn duplicate_search_hit(
        &mut self,
        path: String,
        hit: vault::SearchHit,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let task = WindowHit::start(self, path.clone(), hit.clone(), cx);
        self.defer_hit(task, w, cx, move |checked, d, w, cx| {
            match checked.resolve(d, cx) {
                Ok((Destination::Existing(id), range)) => {
                    if let Some(t) = d.link_source(id) {
                        let text = t.e.read(cx).committed_text().clone();
                        d.duplicate_range(id, text, range, w, cx);
                    }
                }
                Ok((Destination::Fresh(note), range)) => d.finish_search_jump(
                    path,
                    hit.row,
                    Some(Selection {
                        range,
                        preserve_reading: false,
                    }),
                    Some(PreparedOpen::NewTab(note)),
                    w,
                    cx,
                ),
                Err(message) => {
                    d.status = message;
                    cx.notify();
                }
            }
        });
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
    /// Handle explicit file placements from searches, query blocks and backlinks.
    pub(crate) fn place_file_result(
        &mut self,
        path: &str,
        hit: Option<&vault::SearchHit>,
        opening: crate::search_panel::SearchOpen,
        origin: ResultOrigin,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::search_panel::{SearchOpen, SearchPlace};
        if !opening.file_placement(&self.v, path) || self.v.contains_note(path) {
            return false;
        }
        let pane = origin.pane();
        if !origin.current(self, cx) || self.mcp_dialog_open() || self.jump_busy(cx) {
            return true;
        }
        if opening == SearchOpen::Duplicate && !self.can_open_document_tab(path) {
            self.status = self
                .appearance
                .language
                .text(
                    "Вкладка недоступна. Обновите результаты или верните файл из отдельного окна",
                    "Tab unavailable. Refresh results or dock the file",
                )
                .into();
            cx.notify();
            return true;
        }
        if let Some(hit) = hit.filter(|h| h.canvas.is_some()) {
            self.resolve_canvas_hit(path.to_owned(), hit, origin, opening, w, cx);
            return true;
        }
        if let Some(pane) = pane
            && !self.focus_base_host(pane, w, cx)
        {
            return true;
        }
        let result = match opening {
            SearchOpen::Duplicate => self.open_document_tab(path, w, cx),
            SearchOpen::Place(SearchPlace::Split { down }) => {
                self.quick_file_split(path, down, w, cx)
            }
            SearchOpen::WINDOW => self.open_quick_file(path, true, w, cx),
            SearchOpen::Current => return false,
        };
        if let Err(message) = result {
            self.status = message;
        }
        cx.notify();
        true
    }

    // Explicit file placements have already been handled by place_file_result.
    // A normal click returns to an existing viewer without toggling playback.
    pub(crate) fn search_viewer(
        &mut self,
        path: &str,
        separate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.v.local_media(path).is_none() {
            return false;
        }
        if !separate
            && !self.media_out.contains_key(path)
            && !self.files_out.contains_key(path)
            && self.video_window(path).is_none()
        {
            return self.v.indexed_page_source(path) && self.reveal_media_tab(path, w, cx);
        }
        if let Err(message) = self.open_quick_file(path, separate, w, cx) {
            self.status = message;
        }
        cx.notify();
        true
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
        if hit.canvas.is_some() && self.v.is_board(&path) {
            self.open_card_match(path, &hit, None, false, w, cx);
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
        let input = self.q.read(cx).value();
        let owner = w.window_handle();
        let focus = w.focused(cx);
        let mirror = MirrorOrigin::capture(self, cx);
        if self.selected_link(false).is_some() && mirror.is_none() {
            return;
        }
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
                    let unchanged = if let Some(mirror) = mirror {
                        mirror.current(s, cx)
                    } else if s.selected_link(false).is_some() {
                        false
                    } else {
                        match (origin, s.tabs.get(s.active)) {
                            (Some((before, selections)), Some(t)) => {
                                before.current(t, cx) && selections == t.e.read(cx).selections()
                            }
                            (None, None) => true,
                            _ => false,
                        }
                    };
                    if unchanged
                        && !s.jump_busy(cx)
                        && side == s.split.as_ref().map(|p| p.state.second_active)
                        && s.query_id == query
                        && s.q.read(cx).value() == input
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

mod full;
pub(crate) use full::{MatchCopy, MatchRead};
