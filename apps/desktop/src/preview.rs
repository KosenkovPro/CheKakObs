use super::*;
use vault::PreviewTarget;
mod agent;
mod cards;
mod card;
mod links;
mod markers;
pub(crate) use markers::NoteAction;

pub(super) struct Content {
    pub path: String,
    pub text: String,
    pub lines: Vec<vault::ReadingLine>,
    pub picture: Option<(Arc<RenderImage>, [u32; 2])>,
}

fn visible_lines(
    lines: &[vault::ReadingLine],
) -> impl Iterator<Item = (usize, &vault::ReadingLine)> {
    lines.iter().enumerate().filter(|(_, l)| {
        !l.parent_callout
            .and_then(|i| lines.get(i))
            .and_then(|p| p.callout.as_ref())
            .is_some_and(|c| c.fold == Some(true))
    })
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
                path,
                lines: vec![],
                text: format!("{width} × {height}"),
                picture: Some((image, [width, height])),
            });
        }
        let (note, lines) = v.excerpt_page(target, buffers)?;
        Ok(Self {
            path: note.path,
            text: note.text,
            lines,
            picture: None,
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
    Panel(u64),
    Results(std::sync::Weak<()>, Option<AnyWindowHandle>),
}
impl SearchSource {
    fn window(&self) -> Option<AnyWindowHandle> {
        match self {
            Self::Panel(_) => None,
            Self::Results(_, h) => *h,
        }
    }
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Panel(a), Self::Panel(b)) => a == b,
            (Self::Results(a, x), Self::Results(b, y)) => x == y && a.ptr_eq(b),
            _ => false,
        }
    }
    fn current(&self, desk: &Desk, cx: &App) -> bool {
        desk.workspace.search_enabled
            && match self {
                Self::Panel(id) => desk.query_id == *id && desk.search_ready(cx),
                Self::Results(token, h) => {
                    token.strong_count() > 0 && h.is_none_or(|window| desk.has_window(window))
                }
            }
    }
}

pub(super) struct Hover {
    desk: WeakEntity<Desk>,
    bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    entered: std::cell::Cell<bool>,
    scroll: ScrollHandle,
    snapshots: Vec<Snapshot>,
    source: Option<Source>,
    search: Option<SearchSource>,
    vault: std::sync::Weak<Vault>,
    pub(super) generation: Arc<()>,
    serial: u64,
    pub position: Point<Pixels>,
    pub(super) target: PreviewTarget,
    pub result: Option<vault::Result<Content>>,
    _task: Task<()>,
    pub(super) ctrl: bool,
}
impl Hover {
    pub(super) fn in_window(&self, window: Option<AnyWindowHandle>) -> bool {
        self.source
            .as_ref()
            .and_then(|s| s.window)
            .or_else(|| self.search.as_ref().and_then(SearchSource::window))
            .map(|w| w.window_id())
            == window.map(|w| w.window_id())
    }
    fn valid(&self, s: &Desk, cx: &App) -> bool {
        if !self.vault.ptr_eq(&Arc::downgrade(&s.v))
            || self
                .search
                .as_ref()
                .is_some_and(|origin| !origin.current(s, cx))
        {
            return false;
        }
        // A stale target can be edited in another pane while the pointer stays still.
        if let Some(Ok(data)) = &self.result
            && data.picture.is_none()
        {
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
        if let Some(anchor)=&origin.card
            && !s.current_card_anchor(id,origin.window,anchor,cx) {
            return false;
        }
        let e = origin.editor.read(cx);
        if e.is_composing() || !ropey::extra::esoterica::ropes_are_instances(e.text(), &origin.text)
        {
            return false;
        }
        if origin
            .reader
            .as_ref()
            .is_some_and(|page| page.strong_count() == 0)
        {
            return false;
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
    pub(super) fn editor_preview(
        &mut self,
        (target,card): (PreviewTarget,Option<CardAnchor>),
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
        if let Some(result) = self.hover.take().and_then(|h| h.result) {
            if let Ok(Content {
                picture: Some((image, _)),
                ..
            }) = result
            {
                cx.drop_image(image, None)
            }
            cx.notify()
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
        if self.workspace.page_preview && origin.current(self, cx) && self.v.can_preview(path) {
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
            || (ctrl && !(e.modifiers.control || e.modifiers.platform))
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
        let token = Arc::downgrade(&generation);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(330))
                .await;
            let Ok(Some(buffers)) = this.update(cx, |s, cx| {
                s.validate_hover(cx);
                let h = s.hover.as_mut()?;
                if !token.ptr_eq(&Arc::downgrade(&h.generation)) {
                    return None;
                }
                let mut buffers = vault::ReadingBuffers::default();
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
                Some(buffers)
            }) else {
                return;
            };
            let weak = token.clone();
            let data = cx
                .background_executor()
                .spawn(async move {
                    Content::load(&vault, &request, &buffers, || weak.strong_count() == 0)
                })
                .await;
            if let Some(token) = token.upgrade() {
                let _ = this.update(cx, |s, cx| s.finish_hover(&token, data, cx));
            }
        });
        #[cfg(test)]
        eprintln!("Request preview {target:?}");
        #[cfg(all(test, windows))]
        smoke::group_preview::clear_interruption();
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.hover = Some(Hover {
            serial: SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            desk: cx.weak_entity(),
            bounds: Default::default(),
            entered: Default::default(),
            scroll: ScrollHandle::new(),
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
                h.snapshots
                    .retain(|t| content.picture.is_none() && t.path == content.path);
            } else {
                h.snapshots.clear();
            }
            h.result = Some(data);
            self.validate_hover(cx);
            cx.notify()
        }
    }
    fn markdown_card(&self, lines: &[vault::ReadingLine], nav: &card::Navigation) -> Div {
        let body = div().text_sm().line_height(px(20.));
        if lines.is_empty() {
            return body.child("Пустая заметка");
        }
        body.children(visible_lines(lines).map(|(i, line)| {
            let parent = line
                .parent_callout
                .and_then(|i| lines.get(i))
                .and_then(|l| l.callout.as_ref());
            let mut row = div().min_h(px(if line.text.is_empty() { 8. } else { 20. }));
            if line.heading {
                let size = match line.heading_level {
                    1 => 21.,
                    2 => 19.,
                    3 => 17.,
                    _ => 15.,
                };
                row = row
                    .text_size(px(size))
                    .line_height(px(size + 6.))
                    .text_color(self.accent())
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb_1();
            }
            if let Some(c) = line.callout.as_ref().or(parent) {
                let color = reading::callout_color(c.kind, self.appearance.light);
                row = row.border_l_2().border_color(color).pl_2();
                if line.callout.is_some() {
                    row = row
                        .flex()
                        .gap_1()
                        .text_color(color)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(vault::callout_icon(c.kind).to_string());
                }
            }
            if line.code.is_some() {
                row = row
                    .font_family(crate::fonts::mono())
                    .bg(self.selected())
                    .px_2();
            }
            row.child(nav.inline(i, line, self.styled_range(line, 0..line.text.len())))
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
        let card_size = preview_size(w.viewport_size())?;
        let nav = card::Navigation::new(h, host);
        let (title, body) = match h.result.as_ref()? {
            Ok(Content {
                path,
                text,
                picture: Some((image, [width, height])),
                ..
            }) => {
                let fit = picture_size(card_size, [*width, *height]);
                let panel = div().flex().justify_center().child(
                    img(image.clone())
                        .w(fit.width)
                        .h(fit.height)
                        .object_fit(ObjectFit::Contain),
                );
                (format!("{text} · {path}"), panel.into_any_element())
            }
            Ok(data) => (
                data.path.clone(),
                self.markdown_card(&data.lines, &nav).into_any_element(),
            ),
            Err(msg) => (
                "Предпросмотр".into(),
                div().text_sm().child(msg.clone()).into_any_element(),
            ),
        };
        let bounds = h.bounds.clone();
        let target = h.target.clone();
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
                    .id("preview-title")
                    .flex_none()
                    .truncate()
                    .text_color(self.accent())
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb_2()
                    .when(h.result.as_ref()?.is_ok(), |d| {
                        d.cursor_pointer().hover(|d| d.underline()).on_click(
                            move |e: &ClickEvent, w, cx| {
                                cx.stop_propagation();
                                nav.visit(
                                    card::Destination::Target(target.clone()),
                                    e.modifiers(),
                                    w,
                                    cx,
                                );
                            },
                        )
                    })
                    .child(title),
            )
            .child(
                div()
                    .id("preview-body")
                    .min_h_0()
                    .overflow_y_scroll()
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
        Some(
            deferred(
                anchored()
                    .attach(
                        Bounds::new(h.position, Size::default()),
                        Anchor::BottomRight,
                    )
                    .offset(point(px(12.), px(16.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(card),
            )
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
            .is_some_and(|h| h.in_window(None) && h.over_card(w.mouse_position()))
        {
            return;
        }
        if ev.modifiers.control || ev.modifiers.platform {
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
                let card = preview_size(size(px(x / scale), px(y / scale))).unwrap();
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
