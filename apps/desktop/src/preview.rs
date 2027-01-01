use super::*;
use vault::PreviewTarget;
mod agent;
mod base;
mod canvas;
mod card;
mod cards;
mod controls;
mod destinations;
mod history;
mod links;
mod markers;
mod media;
mod pages;
mod placement;
pub(crate) use markers::NoteAction;

enum CopyPreview {
    Cell(usize),
    Formula(usize),
    Code,
}

pub(super) struct Content {
    pub media: Option<vault::MediaPreview>,
    pub(super) base: Option<base::Snapshot>,
    pub(crate) canvas: Option<Arc<board::thumbnail::Overview>>,
    pub path: String,
    pub text: String,
    pub lines: Vec<vault::ReadingLine>,
    pub pages: pages::Pages,
    pub picture: Option<(Arc<RenderImage>, [u32; 2])>,
}

fn visible_lines(
    lines: &[vault::ReadingLine],
) -> impl Iterator<Item = (usize, &vault::ReadingLine)> {
    let hidden = reading::lists::hidden_rows(lines);
    lines.iter().enumerate().filter(move |(i, _)| !hidden[*i])
}

impl Content {
    fn load(
        v: &Vault,
        target: &PreviewTarget,
        buffers: &vault::ReadingBuffers,
        cancel: impl Fn() -> bool,
    ) -> vault::Result<Self> {
        if let Some(pdf) = v.preview_pdf(target) {
            return pdf::hover_page(v, pdf?, cancel);
        }
        if let Some(path) = v.preview_picture(target) {
            let path = path?;
            let bytes = v.image_bytes(&path)?;
            let (image, [width, height]) = pictures::hover_image(&path, &bytes)?;
            return Ok(Self {
                base: None,
                canvas: None,
                path,
                lines: vec![],
                pages: Default::default(),
                text: format!("{width} × {height}"),
                picture: Some((image, [width, height])),
                media: None,
            });
        }
        if let Some(result) = v.preview_media(target, &cancel) {
            let media = result?;
            return Ok(Self {
                path: media.path.clone(),
                media: Some(media),
                picture: None,
                text: String::new(),
                pages: Default::default(),
                lines: Vec::new(),
                base: None,
                canvas: None,
            });
        }
        let (note, lines, truncated) = v.preview_document(target, buffers)?;
        if cancel() {
            return Err("Предпросмотр закрыт".into());
        }
        syntax::prepare(syntax::blocks(&lines));
        Ok(Self {
            base: None,
            canvas: None,
            pages: pages::Pages::new(&lines, note.row, truncated),
            path: note.path,
            text: note.text,
            lines,
            picture: None,
            media: None,
        })
    }
}

fn preview_size(viewport: Size<Pixels>) -> Option<Size<Pixels>> {
    let width = (viewport.width - px(16.)).min(px(360.));
    let height = (viewport.height - px(16.)).min(px(272.));
    (width >= px(80.) && height >= px(96.)).then_some(size(width, height))
}
fn picture_size(card: Size<Pixels>, [w, h]: [u32; 2]) -> Size<Pixels> {
    let fit = (f32::from(card.width - px(30.)) / w as f32)
        .min(f32::from(card.height - px(72.)) / h as f32);
    size(px((w as f32 * fit).max(1.)), px((h as f32 * fit).max(1.)))
}

pub(super) type CardAnchor = (std::sync::Weak<vault::LiveNotes>, usize, usize);
struct Source {
    card: Option<CardAnchor>,
    reader: Option<std::sync::Weak<vault::ReadingSources>>,
    editor: Entity<EditorState>,
    text: gpui_component::input::Rope,
    window: Option<AnyWindowHandle>,
}

struct Snapshot {
    path: String,
    editor: EntityId,
    text: gpui_component::input::Rope,
}

#[derive(Clone)]
pub(super) enum SearchSource {
    Explorer(
        std::rc::Weak<Vec<String>>,
        std::sync::Weak<Vault>,
        Option<AnyWindowHandle>,
    ),
    Panel(u64),
    Mention(Arc<crate::backlinks::BacklinkMatch>),
    Results(std::sync::Weak<()>, Option<AnyWindowHandle>),
    Suggestion(std::sync::Weak<()>, Option<AnyWindowHandle>),
}
impl SearchSource {
    fn window(&self) -> Option<AnyWindowHandle> {
        match self {
            Self::Explorer(_, _, h) => *h,
            Self::Panel(_) => None,
            Self::Results(_, h) | Self::Suggestion(_, h) => *h,
            Self::Mention(key) => key.window,
        }
    }
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Explorer(a, v, x), Self::Explorer(b, u, y)) => {
                x == y && a.ptr_eq(b) && v.ptr_eq(u)
            }
            (Self::Panel(a), Self::Panel(b)) => a == b,
            (Self::Mention(a), Self::Mention(b)) => Arc::ptr_eq(a, b),
            (Self::Results(a, x), Self::Results(b, y))
            | (Self::Suggestion(a, x), Self::Suggestion(b, y)) => x == y && a.ptr_eq(b),
            _ => false,
        }
    }
    pub(crate) fn current(&self, desk: &Desk, cx: &App) -> bool {
        match self {
            Self::Explorer(rows, vault, window) => {
                desk.workspace.files_enabled
                    && vault.ptr_eq(&Arc::downgrade(&desk.v))
                    && rows.strong_count() > 0
                    && match window {
                        Some(h) => desk.has_window(*h),
                        None => {
                            rows.ptr_eq(&std::rc::Rc::downgrade(&desk.paths))
                                && desk.tree_rows_current()
                        }
                    }
            }
            Self::Mention(key) => key.current(desk, cx),
            Self::Suggestion(stamp, window) => stamp.upgrade().is_some_and(|stamp| match window {
                Some(h) => desk.window_suggestion_current(*h, &stamp, cx),
                None => desk.main_suggestion_current(&stamp, cx),
            }),
            Self::Panel(id) => {
                desk.workspace.search_enabled && desk.query_id == *id && desk.search_ready(cx)
            }
            Self::Results(token, h) => {
                desk.workspace.search_enabled
                    && token.strong_count() > 0
                    && h.is_none_or(|window| desk.has_window(window))
            }
        }
    }
}

fn next_serial() -> u64 {
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(super) struct Hover {
    frame_pending: bool,
    desk: WeakEntity<Desk>,
    bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    entered: std::cell::Cell<bool>,
    scroll: ScrollHandle,
    tables: reading::tables::Cache,
    snapshots: Vec<Snapshot>,
    source: Option<Source>,
    search: Option<SearchSource>,
    vault: std::sync::Weak<Vault>,
    pub(super) generation: Arc<()>,
    serial: u64,
    strict_line_breaks: bool,
    folding: vault::Folding,
    pub position: Point<Pixels>,
    pub(super) target: PreviewTarget,
    pub result: Option<vault::Result<Content>>,
    _task: Task<()>,
    pub(super) ctrl: bool,
    pub(super) pinned: bool,
    expanded: bool,
    placement: placement::Placement,
    history: history::History,
    visit_window: Option<AnyWindowHandle>,
}
impl Hover {
    fn release_content(&mut self, cx: &mut Context<Desk>) {
        self.frame_pending = false;
        if let Some(Ok(mut content)) = self.result.take() {
            if let Some(base) = &mut content.base {
                base.clear_covers(cx);
            }
            if let Some((image, _)) = content.picture {
                cx.drop_image(image, None);
            }
        }
    }
    pub(super) fn in_window(&self, window: Option<AnyWindowHandle>) -> bool {
        self.source
            .as_ref()
            .and_then(|s| s.window)
            .or_else(|| self.search.as_ref().and_then(SearchSource::window))
            .or(self.visit_window)
            .map(|w| w.window_id())
            == window.map(|w| w.window_id())
    }
    fn valid(&self, s: &Desk, cx: &App) -> bool {
        if self.visit_window.is_some_and(|h| !s.has_window(h))
            || self.strict_line_breaks != s.workspace.strict_line_breaks
            || self.folding != s.workspace.folding()
            || !self.vault.ptr_eq(&Arc::downgrade(&s.v))
            || self
                .search
                .as_ref()
                .is_some_and(|origin| !origin.current(s, cx))
        {
            return false;
        }
        if !s.workspace.canvas && matches!(&self.result, Some(Ok(data)) if data.canvas.is_some()) {
            return false;
        }
        // A stale target can be edited in another pane while the pointer stays still.
        if let Some(Ok(data)) = &self.result
            && data.picture.is_none()
            && data.media.is_none()
        {
            if data.base.is_some() && !s.workspace.bases {
                return false;
            }
            let old = self.snapshots.iter().rev().find(|t| t.path == data.path);
            let current = s
                .tabs
                .iter()
                .chain(s.linked_sources.values())
                .filter(|t| t.n.path == data.path)
                .last();
            match (old, current) {
                (None, None) => (),
                (Some(a), Some(b))
                    if a.editor == b.e.entity_id()
                        && ropey::extra::esoterica::ropes_are_instances(
                            &a.text,
                            b.e.read(cx).committed_text(),
                        ) => {}
                _ => return false,
            }
        }
        let Some(origin) = &self.source else {
            return true;
        };
        let id = origin.editor.entity_id();
        let e = origin.editor.read(cx);
        if e.is_composing() || !ropey::extra::esoterica::ropes_are_instances(e.text(), &origin.text)
        {
            return false;
        }
        if let Some(anchor) = &origin.card {
            if s.mirror_card_anchor(id, origin.window, anchor, cx) {
                return true;
            }
            if !s.current_card_anchor(id, origin.window, anchor, cx) {
                return false;
            }
        }
        if origin
            .reader
            .as_ref()
            .is_some_and(|page| page.strong_count() == 0)
        {
            return false;
        }
        if origin.reader.is_none()
            && origin.card.is_none()
            && let Some(link) = s.visible_link_editor(id, origin.window)
        {
            return s.linked_input(link, cx).is_ok();
        }
        match origin.window {
            None => match &origin.reader {
                None => s.has_live_editor(id),
                Some(page) => s
                    .reader_preview_editor(page)
                    .is_some_and(|e| e.entity_id() == id),
            },
            Some(h) => {
                s.window_tab(h).is_some_and(|t| t.e.entity_id() == id)
                    && !s
                        .window_blanks
                        .get(&h.window_id())
                        .is_some_and(|b| b.contains(&true))
            }
        }
    }
}
impl Desk {
    pub(super) fn validate_hover(&mut self, cx: &mut Context<Self>) {
        if self.hover.as_ref().is_some_and(|h| !h.valid(self, cx)) {
            self.dismiss_hover(cx)
        }
    }
    pub(crate) fn mirror_agent_preview(
        &mut self,
        target: PreviewTarget,
        anchor: CardAnchor,
        editor: Entity<EditorState>,
        window: Option<AnyWindowHandle>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let text = editor.read(cx).text().clone();
        self.begin_hover(
            target,
            position,
            Some(Source {
                editor,
                text,
                window,
                reader: None,
                card: Some(anchor),
            }),
            None,
            false,
            cx,
        );
        cx.notify();
    }

    pub(super) fn editor_preview(
        &mut self,
        (target, card): (PreviewTarget, Option<CardAnchor>),
        e: &MouseMoveEvent,
        editor: Entity<EditorState>,
        window: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        let text = editor.read(cx).text().clone();
        self.request_hover(
            target,
            e,
            Some(Source {
                reader: None,
                card,
                editor,
                text,
                window,
            }),
            None,
            cx,
        )
    }
    #[cfg_attr(test, track_caller)]
    pub(super) fn dismiss_hover(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        if let Some(h) = &self.hover {
            eprintln!(
                "Dismiss preview {:?}, ready={}, at {}",
                h.target,
                h.result.is_some(),
                std::panic::Location::caller()
            );
        }
        if let Some(mut h) = self.hover.take() {
            h.release_content(cx);
            cx.notify();
        }
    }
    pub(super) fn hover_target(
        &mut self,
        target: PreviewTarget,
        e: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        self.request_hover(target, e, None, None, cx)
    }
    pub(super) fn search_preview(
        &mut self,
        path: &str,
        row: Option<u32>,
        origin: SearchSource,
        e: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.page_preview && origin.current(self, cx) && self.previewable_file(path) {
            self.request_hover(
                PreviewTarget::File(path.to_owned(), row),
                e,
                None,
                Some(origin),
                cx,
            );
        }
    }
    fn request_hover(
        &mut self,
        target: PreviewTarget,
        e: &MouseMoveEvent,
        source: Option<Source>,
        search: Option<SearchSource>,
        cx: &mut Context<Self>,
    ) {
        let window = source
            .as_ref()
            .and_then(|s| s.window)
            .or_else(|| search.as_ref().and_then(SearchSource::window));
        if self
            .hover
            .as_ref()
            .is_some_and(|h| h.in_window(window) && h.pinned && h.valid(self, cx))
        {
            return;
        }
        if !e.dragging()
            && self.hover.as_ref().is_some_and(|h| {
                h.bounds.get().is_some()
                    && h.in_window(window)
                    && h.keep_at(e.position)
                    && h.valid(self, cx)
            })
        {
            return;
        }
        let ctrl =
            source.as_ref().is_some_and(|s| s.reader.is_none()) || self.workspace.preview_ctrl;
        if !self.workspace.page_preview
            || e.dragging()
            || (ctrl && !crate::hotkeys::primary(e.modifiers))
        {
            self.dismiss_hover(cx);
            return;
        }
        self.validate_hover(cx);
        if let Some(h) = &mut self.hover
            && h.source.as_ref().map(|s| s.editor.entity_id())
                == source.as_ref().map(|s| s.editor.entity_id())
            && h.in_window(window)
            && match (&h.search, &search) {
                (Some(a), Some(b)) => a.same(b),
                (None, None) => true,
                _ => false,
            }
            && h.target == target
            && h.ctrl == ctrl
        {
            if h.position != e.position && h.result.is_some() {
                cx.notify()
            }
            h.position = e.position;
            h.bounds.set(None);
            h.entered.set(false);
            return;
        }
        self.begin_hover(target, e.position, source, search, ctrl, cx)
    }
    fn preview_task(
        vault: Arc<Vault>,
        request: PreviewTarget,
        generation: &Arc<()>,
        delay: bool,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let token = Arc::downgrade(generation);
        cx.spawn(async move |this, cx| {
            if delay {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(330))
                    .await;
            }
            let Ok(Some((buffers, base, canvas, light, lang))) = this.update(cx, |s, cx| {
                s.validate_hover(cx);
                let h = s.hover.as_mut()?;
                if !token.ptr_eq(&Arc::downgrade(&h.generation)) {
                    return None;
                }
                let mut buffers = vault::ReadingBuffers::default()
                    .with_strict_line_breaks(s.workspace.strict_line_breaks)
                    .with_folding(s.workspace.folding());
                h.snapshots = s
                    .tabs
                    .iter()
                    .chain(s.linked_sources.values())
                    .map(|t| {
                        let text = t.e.read(cx).committed_text().clone();
                        let copy = text.clone();
                        buffers.insert(&t.n, move || copy.to_string());
                        Snapshot {
                            path: t.n.path.clone(),
                            editor: t.e.entity_id(),
                            text,
                        }
                    })
                    .collect();
                Some((
                    buffers,
                    s.base_request(&request),
                    s.workspace.canvas,
                    s.appearance.light,
                    s.appearance.language,
                ))
            }) else {
                return;
            };
            let weak = token.clone();
            let data = cx
                .background_executor()
                .spawn(async move {
                    let board = match &request {
                        PreviewTarget::File(path, _) | PreviewTarget::Fragment(path, _)
                            if vault.is_board(path) =>
                        {
                            Some(Ok(path.clone()))
                        }
                        PreviewTarget::Link(from, link) => vault.board_target(from, link),
                        _ => None,
                    };
                    if let Some(path) = board {
                        if !canvas {
                            return Err(lang
                                .text("Включите модуль «Холст»", "Enable the Canvas plugin")
                                .into());
                        }
                        board::thumbnail::load(&vault, path?, light, lang, || {
                            weak.strong_count() == 0
                        })
                    } else if let Some(base) = base {
                        Content::load_base(&vault, base?, || weak.strong_count() == 0)
                    } else {
                        Content::load(&vault, &request, &buffers, || weak.strong_count() == 0)
                    }
                })
                .await;
            let Ok(Some((vault, path, time, source))) = this.update(cx, |s, cx| {
                let current = token.upgrade()?;
                s.finish_hover(&current, data, cx);
                let h = s.hover.as_mut()?;
                if !Arc::ptr_eq(&current, &h.generation) {
                    return None;
                }
                let media = h.result.as_mut()?.as_mut().ok()?.media.as_mut()?;
                let source = media.take_video_source()?;
                h.frame_pending = true;
                Some((s.v.clone(), media.path.clone(), media.time, source))
            }) else {
                return;
            };
            let timeout = cx
                .background_executor()
                .timer(std::time::Duration::from_secs(5));
            let frame = cx
                .background_executor()
                .spawn(web::thumbnail(vault, path, time, source, timeout))
                .await;
            let _ = this.update(cx, |s, cx| {
                s.validate_hover(cx);
                let Some(h) = s.hover.as_mut() else { return };
                if !token.ptr_eq(&Arc::downgrade(&h.generation)) || !h.frame_pending {
                    return;
                }
                h.frame_pending = false;
                if let Some((image, size, duration)) = frame
                    && let Some(Ok(content)) = h.result.as_mut()
                    && let Some(media) = content.media.as_mut()
                {
                    media.duration_ms = duration.or(media.duration_ms);
                    content.picture = Some((image, size));
                    h.bounds.set(None);
                }
                if h.pinned {
                    h.serial = next_serial();
                }
                cx.notify();
            });
        })
    }
    fn begin_hover(
        &mut self,
        target: PreviewTarget,
        position: Point<Pixels>,
        source: Option<Source>,
        search: Option<SearchSource>,
        ctrl: bool,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_hover(cx);
        let vault = self.v.clone();
        let request = target.clone();
        let weak = Arc::downgrade(&vault);
        let generation = Arc::new(());
        let task = Self::preview_task(vault, request, &generation, true, cx);
        #[cfg(test)]
        eprintln!("Request preview {target:?}");
        #[cfg(all(test, windows))]
        smoke::group_preview::clear_interruption();
        self.hover = Some(Hover {
            frame_pending: false,
            strict_line_breaks: self.workspace.strict_line_breaks,
            folding: self.workspace.folding(),
            serial: next_serial(),
            pinned: false,
            expanded: false,
            placement: Default::default(),
            history: Default::default(),
            visit_window: None,
            desk: cx.weak_entity(),
            bounds: Default::default(),
            entered: Default::default(),
            scroll: ScrollHandle::new(),
            tables: Default::default(),
            snapshots: Vec::new(),
            vault: weak,
            source,
            search,
            generation,
            target,
            position,
            result: None,
            _task: task,
            ctrl,
        })
    }
    pub(super) fn finish_hover(
        &mut self,
        token: &Arc<()>,
        data: vault::Result<Content>,
        cx: &mut Context<Self>,
    ) {
        self.validate_hover(cx);
        if let Some(h) = &mut self.hover
            && Arc::ptr_eq(&h.generation, token)
        {
            if let Ok(content) = &data {
                h.snapshots.retain(|t| {
                    content.picture.is_none() && content.media.is_none() && t.path == content.path
                });
            } else {
                h.snapshots.clear();
            }
            let mut data = data;
            h.restore_preview(&mut data);
            if h.pinned {
                h.serial = next_serial();
            }
            h.result = Some(data);
            self.validate_hover(cx);
            self.load_preview_covers(cx);
            cx.notify()
        }
    }
    fn set_preview_fold(
        &mut self,
        row: usize,
        kind: &str,
        collapsed: bool,
        nested: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
            || !self.workspace.page_preview
            || !self.hover.as_ref().is_some_and(|h| h.valid(self, cx))
        {
            return Err("Preview unavailable");
        }
        let h = self.hover.as_mut().ok_or("Preview closed")?;
        let data = h
            .result
            .as_mut()
            .and_then(|r| r.as_mut().ok())
            .ok_or("Wait for a successful preview")?;
        if !data.page_lines().any(|(i, _)| i == row) {
            return Err("Hidden or missing preview row");
        }
        match kind {
            "block" if data.lines[row].layout.fold_end.is_some() => {
                reading::lists::set_block(&mut data.lines, row, nested, collapsed);
            }
            "callout" => {
                if !reading::lists::set_callout(&mut data.lines, row, nested, collapsed) {
                    return Err("This callout cannot be folded");
                }
            }
            _ => return Err("Invalid fold target"),
        }
        data.pages.refresh(&data.lines);
        h.serial = next_serial();
        h.generation = Arc::new(());
        cx.notify();
        Ok(())
    }

    fn copy_preview_text(
        &mut self,
        row: usize,
        target: CopyPreview,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
            || !self.workspace.page_preview
        {
            return Err("Preview unavailable");
        }
        let data = self
            .hover
            .as_ref()
            .filter(|h| h.valid(self, cx))
            .and_then(|h| h.result.as_ref()?.as_ref().ok())
            .ok_or("Refresh the preview")?;
        if let Some(base) = &data.base {
            let CopyPreview::Cell(column) = target else {
                return Err("Choose a base cell");
            };
            if !data.pages.indices().any(|i| i == row)
                || self.v.base_changed(&data.path, &base.revision)
            {
                return Err("Base changed or row unavailable. Refresh the preview");
            }
            let text = base
                .rows
                .get(row)
                .and_then(|item| item.cells.get(column))
                .filter(|value| !value.trim().is_empty() && column < base.headers.len())
                .ok_or("Missing or empty base cell")?;
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            self.status = self
                .appearance
                .language
                .text("Текст ячейки скопирован", "Cell text copied")
                .into();
            cx.notify();
            return Ok(());
        }
        let (_, line) = data
            .page_lines()
            .find(|(i, _)| *i == row)
            .ok_or("Hidden or missing preview row")?;
        let (text, status) = if let CopyPreview::Formula(i) = target {
            let formula = reading::source::formulas(line)
                .nth(i)
                .ok_or("Unknown formula")?;
            (formula.source.as_ref(), "Формула LaTeX скопирована")
        } else if let CopyPreview::Cell(column) = target {
            let text = line
                .table
                .as_ref()
                .and_then(|t| t.cells.get(column))
                .and_then(|range| line.text.get(range.clone()))
                .filter(|text| !text.trim().is_empty())
                .ok_or("Missing or empty preview cell")?;
            (text, "Текст ячейки скопирован")
        } else {
            let code = line
                .code
                .as_ref()
                .filter(|c| c.info.first || data.pages.is_first(row))
                .filter(|c| !c.info.contents.is_empty())
                .ok_or("Choose a code header on this page")?;
            (
                code.info.contents.as_ref(),
                "Код из предпросмотра скопирован",
            )
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.status = status.into();
        cx.notify();
        Ok(())
    }

    fn markdown_card(
        &self,
        data: &Content,
        nav: &card::Navigation,
        tables: &reading::tables::Cache,
        cx: &App,
    ) -> Div {
        let lines = &data.lines;
        let interval = self.appearance.note_line_height();
        let body = div()
            .text_sm()
            .line_height(px(20.))
            .when_some(interval, |d, h| d.line_height(relative(h)));
        if lines.is_empty() {
            return body.child("Пустая заметка");
        }
        let fold_width = self
            .appearance
            .theme_colors
            .tasks(self.appearance.light)
            .folding_offset(14.)
            .unwrap_or(17.);
        body.children(data.page_lines().map(|(i, line)| {
            let parent = line
                .parent_callout
                .and_then(|i| lines.get(i))
                .and_then(|l| l.callout.as_ref());
            if let Some(height) = reading::lists::paragraph_row(
                line.layout,
                reading::colors::tasks(self.appearance.light),
                14.,
            ) {
                return div().h(height).flex_none();
            }
            let mut row = div().min_h(px(if line.text.is_empty() { 8. } else { 20. }));
            let layout = line.layout;
            let block = line.callout.as_ref().or(parent);
            let quoted = layout.quotes.saturating_sub(usize::from(block.is_some()));
            let light = self.appearance.light;
            let quote = (quoted > 0 && block.is_none())
                .then(|| reading::colors::quote(light, 14., self.accent()));
            let indent = reading::lists::indent(layout.list_depth, 14, light)
                + quote.map_or(quoted.saturating_sub(1).min(7) as f32 * 10., |q| {
                    q.extra(quoted, 1.)
                });
            row = row.mt(reading::lists::gap(layout, 14, light));
            let plain = reading::lists::plain_indent(layout, 14);
            row = row.ml(px((indent + plain).min(88.)));
            if (layout.plain_guides != 0 || layout.list_depth > 1)
                && indent + plain <= 88.
                && self.workspace.show_indent_guides()
            {
                row =
                    row.relative()
                        .child(reading::lists::guides(layout, 14, self.appearance.light));
            }
            if let Some(q) = quote {
                row = q.nested(row, quoted.min(1 + (88. / (q.width + 8.)) as usize), 1.);
            }
            if layout.rule && line.table.is_none() && line.code.is_none() {
                return row
                    .py_2()
                    .child(div().h(px(1.)).w_full().bg(self.chrome_line()));
            }
            if let Some(end) = layout.fold_end.filter(|end| *end > i + 1) {
                row = row.flex().items_start().child(nav.fold_button(
                    i,
                    "block",
                    layout.folded,
                    end > i + 2,
                    fold_width,
                ));
            } else if layout.indent_columns.is_some() {
                row = row
                    .flex()
                    .items_start()
                    .child(div().w(px(fold_width)).flex_none());
            }
            if let Some(closed) = line.callout.as_ref().and_then(|c| c.fold) {
                row = row
                    .flex()
                    .items_start()
                    .child(nav.fold_button(i, "callout", closed, true, 17.));
            }
            if layout.list_depth > 0 && layout.prefix_bytes > 0 {
                row = row
                    .flex()
                    .items_start()
                    .child(reading::lists::marker(layout, light, 14));
            }
            if line.heading {
                let size = match line.heading_level {
                    1 => 21.,
                    2 => 19.,
                    3 => 17.,
                    _ => 15.,
                };
                let style = reading::colors::tasks(light);
                let height = style.heading_size(line.heading_level, 14.).unwrap_or(size) + 6.;
                row = row
                    .line_height(px(height))
                    .when_some(interval, |d, h| d.line_height(relative(h)));
                row = reading::lists::heading_text(
                    row.mt(reading::lists::heading_margin(line, style, 14.)),
                    style,
                    line.heading_level,
                    14.,
                    size,
                )
                .text_color(reading::colors::heading(
                    self.appearance.light,
                    line.heading_level,
                    self.accent(),
                ))
                .mb_1();
            }
            if let Some(c) = line.callout.as_ref().or(parent) {
                let color = reading::callout_color(c.kind, &c.identifier, self.appearance.light);
                row = reading::colors::frame(
                    row.bg(Rgba { a: 0.1, ..color }).pl_2(),
                    lines,
                    i,
                    color,
                    self.appearance.light,
                    14.,
                );
                if line.callout.is_some() {
                    row = row
                        .flex()
                        .gap_1()
                        .text_color(color)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(reading::callout_icons::element(
                            c,
                            self.appearance.light,
                            color,
                            14.,
                        ));
                }
            }
            if let Some(code) = &line.code {
                if code.info.first || data.pages.is_first(i) {
                    row = row.child(nav.code_header(i, &code.info, self.muted_text()));
                }
                row = row
                    .map(crate::fonts::code_style)
                    .when_some(
                        reading::colors::get(self.appearance.light, "--code-normal"),
                        |el, c| el.text_color(c),
                    )
                    .bg(reading::colors::color(
                        self.appearance.light,
                        "--code-background",
                        self.selected(),
                    ))
                    .px_2();
            }
            let inline = |range: std::ops::Range<usize>| {
                let text = |part: std::ops::Range<usize>| {
                    nav.inline(i, line, part.clone(), self.styled_range(line, part))
                };
                let mut start = range.start;
                let mut flow = div().min_w_0().flex().flex_wrap().items_center();
                for (span, action) in &line.spans {
                    let vault::Inline::Formula(f) = action else {
                        continue;
                    };
                    if span.start < start || span.end > range.end || span.is_empty() {
                        continue;
                    }
                    let Some(view) = self.figures.view(f) else {
                        continue;
                    };
                    if start < span.start {
                        flow = flow.child(text(start..span.start));
                    }
                    flow = flow.child(view);
                    start = span.end;
                }
                if start == range.start {
                    return text(range);
                }
                if start < range.end {
                    flow = flow.child(text(start..range.end));
                }
                flow.into_any_element()
            };
            let row = if let Some(table) = &line.table {
                let font = px(self.appearance.note_font() as f32);
                row.map(crate::fonts::note_style(self.appearance.mono))
                    .text_size(font)
                    .line_height(font * interval.unwrap_or(1.4))
                    .child(
                        self.table_grid(
                            table,
                            tables
                                .columns(self, lines, i, table, cx)
                                .on_page(data.pages.is_first(i)),
                            i,
                            inline,
                            |j, cell| {
                                if table.cells[j].is_empty() {
                                    cell
                                } else {
                                    nav.copy_button(
                                        i,
                                        j,
                                        cell,
                                        self.muted_text(),
                                        self.appearance.language,
                                    )
                                }
                            },
                        ),
                    )
            } else {
                row.child(inline(layout.prefix_bytes..line.text.len()))
            };
            let mut formulas = reading::source::formulas(line).peekable();
            if formulas.peek().is_none() {
                return row;
            }
            div().child(row).child(
                div()
                    .id(("preview-formulas", i))
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .text_xs()
                    .text_color(self.muted_text())
                    .children(
                        formulas
                            .enumerate()
                            .map(|(index, f)| nav.formula_button(i, index, f)),
                    ),
            )
        }))
    }

    pub(super) fn hover_card(
        &self,
        window: Option<AnyWindowHandle>,
        w: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        self.hover_card_in(window, None, w, cx)
    }
    pub(super) fn hover_card_in(
        &self,
        window: Option<AnyWindowHandle>,
        host: Option<AnyWindowHandle>,
        w: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let h = self
            .hover
            .as_ref()
            .filter(|h| h.in_window(window) && h.valid(self, cx))?;
        let card_size = controls::card_size(w.viewport_size(), h.expanded)?;
        let nav = card::Navigation::new(h, host);
        let (title, body) = match h.result.as_ref() {
            None if h.pinned => (
                self.appearance
                    .language
                    .text("Предпросмотр", "Preview")
                    .into(),
                div()
                    .text_sm()
                    .child(self.appearance.language.text("Загрузка…", "Loading…"))
                    .into_any_element(),
            ),
            None => return None,
            Some(Ok(Content {
                media: Some(media),
                picture,
                ..
            })) => (
                media.path.clone(),
                self.media_preview_card(media, card_size, picture.as_ref(), h.frame_pending),
            ),
            Some(Ok(Content {
                path,
                text,
                picture: Some((image, [width, height])),
                canvas,
                ..
            })) => {
                let fit = picture_size(card_size, [*width, *height]);
                let panel = div().flex().justify_center().child(
                    img(image.clone())
                        .w(fit.width)
                        .h(fit.height)
                        .object_fit(ObjectFit::Contain),
                );
                let body = if let Some(overview) = canvas {
                    nav.canvas_panel(panel, overview.clone(), self.appearance.language)
                } else {
                    panel.into_any_element()
                };
                (format!("{text} · {path}"), body)
            }
            Some(Ok(data)) if data.base.is_some() => {
                let base = data.base.as_ref().unwrap();
                (
                    format!("{} · {}", base.name, data.path),
                    self.base_card(base, &data.pages, &nav).into_any_element(),
                )
            }
            Some(Ok(data)) => (
                data.path.clone(),
                self.markdown_card(data, &nav, &h.tables, cx)
                    .into_any_element(),
            ),
            Some(Err(msg)) => (
                self.appearance
                    .language
                    .text("Предпросмотр", "Preview")
                    .into(),
                div().text_sm().child(msg.clone()).into_any_element(),
            ),
        };
        let bounds = h.bounds.clone();
        let target = h.target.clone();
        let hint = self.appearance.language.text(
            "Открыть файл · Alt+щелчок по ссылке внутри карточки открывает её здесь",
            "Open file · Alt-click a link inside this preview to stay here",
        );
        let title_dest = card::Destination::Target(target.clone());
        let lang = self.appearance.language;
        let menu_nav = nav.clone();
        let controls = h
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|data| nav.pages(data, self.appearance.language));
        let card = div()
            .id("page-preview")
            .relative()
            .occlude()
            .w(card_size.width)
            .max_h(card_size.height)
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(self.panel())
            .border_1()
            .border_color(self.selected())
            .rounded_lg()
            .shadow_lg()
            .p_3()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .mb_2()
                    .when(h.moving() || card_size.width >= px(132.), |d| {
                        d.child(h.grip(self.appearance.language))
                    })
                    .child(
                        div()
                            .id("preview-title")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(self.accent())
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(h.result.as_ref().is_some_and(Result::is_ok), |d| {
                                d.cursor_pointer()
                                    .hover(|d| d.underline())
                                    .tooltip(move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                                    })
                                    .on_click(move |e: &ClickEvent, w, cx| {
                                        cx.stop_propagation();
                                        nav.visit(
                                            card::Destination::Target(target.clone()),
                                            e.modifiers(),
                                            w,
                                            cx,
                                        );
                                    })
                            })
                            .child(title)
                            .context_menu(move |mut menu, _, cx| {
                                use crate::search_panel::SearchOpen;
                                let Ok(Some((tab, split, window))) =
                                    menu_nav.desk.read_with(cx, |d, cx| {
                                        let hover = d.hover.as_ref()?;
                                        if !menu_nav
                                            .generation
                                            .ptr_eq(&Arc::downgrade(&hover.generation))
                                            || !hover.valid(d, cx)
                                            || !hover.result.as_ref().is_some_and(Result::is_ok)
                                        {
                                            return None;
                                        }
                                        Some((
                                            title_dest.supports_place(d, SearchOpen::Duplicate),
                                            title_dest.supports_place(d, SearchOpen::split(false)),
                                            title_dest.supports_place(d, SearchOpen::WINDOW),
                                        ))
                                    })
                                else {
                                    return menu;
                                };
                                for (enabled, label, place) in [
                                    (
                                        tab,
                                        lang.text("Открыть во вкладке", "Open in tab"),
                                        SearchOpen::Duplicate,
                                    ),
                                    (
                                        split,
                                        lang.text("Открыть справа", "Open to the right"),
                                        SearchOpen::split(false),
                                    ),
                                    (
                                        split,
                                        lang.text("Открыть снизу", "Open below"),
                                        SearchOpen::split(true),
                                    ),
                                    (
                                        window,
                                        lang.text("Открыть в отдельном окне", "Open in new window"),
                                        SearchOpen::WINDOW,
                                    ),
                                ] {
                                    if !enabled {
                                        continue;
                                    }
                                    let nav = menu_nav.clone();
                                    let dest = title_dest.clone();
                                    menu = menu.item(PopupMenuItem::new(label).on_click(
                                        move |_, w, cx| {
                                            let nav = nav.clone();
                                            let dest = dest.clone();
                                            w.defer(cx, move |w, cx| {
                                                nav.visit_at(
                                                    dest,
                                                    Modifiers::default(),
                                                    Some(place),
                                                    w,
                                                    cx,
                                                )
                                            });
                                        },
                                    ));
                                }
                                menu
                            }),
                    )
                    .child(self.preview_buttons(h, card_size.width)),
            )
            .children(controls)
            .child(
                div()
                    .id("preview-body")
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(
                        h.result
                            .as_ref()
                            .and_then(|r| r.as_ref().ok())
                            .is_some_and(|d| d.base.as_ref().is_some_and(|b| b.horizontal())),
                        |v| v.overflow_scroll(),
                    )
                    .track_scroll(&h.scroll)
                    .child(body),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |area, _, _w, _| {
                        bounds.set(Some(area));
                        #[cfg(all(test, windows))]
                        smoke::group_preview::painted(area, _w);
                    },
                )
                .absolute()
                .inset_0(),
            );
        let placement = match h.placement.origin {
            Some(at) => anchored().position(at),
            None => anchored()
                .attach(
                    Bounds::new(h.position, Size::default()),
                    Anchor::BottomRight,
                )
                .offset(point(px(12.), px(16.))),
        };
        Some(
            deferred(placement.snap_to_window_with_margin(px(8.)).child(card))
                .with_priority(2)
                .into_any_element(),
        )
    }
    pub(super) fn hover_modifiers(
        &mut self,
        ev: &ModifiersChangedEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .hover
            .as_ref()
            .is_some_and(|h| h.in_window(None) && (h.pinned || h.over_card(w.mouse_position())))
        {
            return;
        }
        if crate::hotkeys::primary(ev.modifiers) {
            if self.workspace.page_preview
                && self.picker.is_none()
                && self.review.is_none()
                && self.move_progress.is_none()
            {
                self.hover_under_pointer(
                    &MouseMoveEvent {
                        position: w.mouse_position(),
                        modifiers: ev.modifiers,
                        pressed_button: None,
                    },
                    cx,
                )
            }
        } else if self
            .hover
            .as_ref()
            .is_some_and(|h| h.ctrl && h.in_window(None))
        {
            self.dismiss_hover(cx)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{picture_size, preview_size, px, size};
    #[test]
    fn preview_fits_logical_viewports_at_common_scales() {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            for (x, y) in [(640., 400.), (1920., 1080.)] {
                let viewport = size(px(x / scale), px(y / scale));
                let card = preview_size(viewport).unwrap();
                assert_eq!(super::controls::card_size(viewport, false), Some(card));
                let expanded = super::controls::card_size(viewport, true).unwrap();
                assert!(expanded.width >= card.width && expanded.height >= card.height);
                assert!(expanded.width + px(16.) <= viewport.width);
                assert!(expanded.height + px(16.) <= viewport.height);
                assert!(f32::from(card.width + px(16.)) * scale <= x + 0.01);
                assert!(f32::from(card.height + px(16.)) * scale <= y + 0.01);
                for dims in [[2400, 800], [500, 1000], [1, 8192], [8192, 1]] {
                    let pic = picture_size(card, dims);
                    assert!(pic.width + px(30.) <= card.width + px(0.01));
                    assert!(pic.height + px(72.) <= card.height + px(0.01));
                    assert!(pic.width >= px(1.) && pic.height >= px(1.));
                    if dims[0].min(dims[1]) > 1 {
                        assert!(
                            (f32::from(pic.width) / f32::from(pic.height)
                                - dims[0] as f32 / dims[1] as f32)
                                .abs()
                                < 0.001
                        );
                    }
                }
            }
        }
        assert!(preview_size(size(px(50.), px(90.))).is_none());
    }
}
