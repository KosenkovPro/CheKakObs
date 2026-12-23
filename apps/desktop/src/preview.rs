use super::*;
use vault::PreviewTarget;

pub(super) struct Content {
    pub path: String,
    pub text: String,
    pub lines: Vec<vault::ReadingLine>,
    pub picture: Option<(Arc<RenderImage>, [u32; 2])>,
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

struct Source {
    editor: Entity<EditorState>,
    text: gpui_component::input::Rope,
    window: Option<AnyWindowHandle>,
}

struct Snapshot {
    path: String,
    editor: EntityId,
    text: gpui_component::input::Rope,
}

pub(super) struct Hover {
    snapshots: Vec<Snapshot>,
    source: Option<Source>,
    vault: std::sync::Weak<Vault>,
    pub(super) generation: Arc<()>,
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
            .map(|w| w.window_id())
            == window.map(|w| w.window_id())
    }
    fn valid(&self, s: &Desk, cx: &App) -> bool {
        if !self.vault.ptr_eq(&Arc::downgrade(&s.v)) {
            return false;
        }
        // A stale target can be edited in another pane while the pointer stays still.
        if let Some(Ok(data)) = &self.result
            && data.picture.is_none()
        {
            let old = self.snapshots.iter().rev().find(|t| t.path == data.path);
            let current = s.tabs.iter().rev().find(|t| t.n.path == data.path);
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
        match origin.window {
            None => s.has_live_editor(id),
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
        target: PreviewTarget,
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
                editor,
                text,
                window,
            }),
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
        self.request_hover(target, e, None, cx)
    }
    fn request_hover(
        &mut self,
        target: PreviewTarget,
        e: &MouseMoveEvent,
        source: Option<Source>,
        cx: &mut Context<Self>,
    ) {
        let ctrl = source.is_some() || self.workspace.preview_ctrl;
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
            && h.in_window(source.as_ref().and_then(|s| s.window))
            && h.target == target
            && h.ctrl == ctrl
        {
            if h.position != e.position && h.result.is_some() {
                cx.notify()
            }
            h.position = e.position;
            return;
        }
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
                let h = s.hover.as_mut()?;
                if !token.ptr_eq(&Arc::downgrade(&h.generation)) {
                    return None;
                }
                let mut buffers = vault::ReadingBuffers::default();
                h.snapshots = s
                    .tabs
                    .iter()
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
        self.hover = Some(Hover {
            snapshots: Vec::new(),
            vault: weak,
            source,
            generation,
            target,
            position: e.position,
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
    fn markdown_card(&self, lines: &[vault::ReadingLine]) -> Div {
        let body = div().text_sm().line_height(px(20.));
        if lines.is_empty() {
            return body.child("Пустая заметка");
        }
        body.children(lines.iter().filter_map(|line| {
            let parent = line
                .parent_callout
                .and_then(|i| lines.get(i))
                .and_then(|l| l.callout.as_ref());
            if parent.is_some_and(|c| c.fold == Some(true)) {
                return None;
            }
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
                row = row.font_family("Consolas").bg(self.selected()).px_2();
            }
            Some(row.child(self.styled_range(line, 0..line.text.len())))
        }))
    }

    pub(super) fn hover_card(
        &self,
        window: Option<AnyWindowHandle>,
        w: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let h = self
            .hover
            .as_ref()
            .filter(|h| h.in_window(window) && h.valid(self, cx))?;
        let card_size = preview_size(w.viewport_size())?;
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
                self.markdown_card(&data.lines).into_any_element(),
            ),
            Err(msg) => (
                "Предпросмотр".into(),
                div().text_sm().child(msg.clone()).into_any_element(),
            ),
        };
        let card = div()
            .w(card_size.width)
            .max_h(card_size.height)
            .overflow_hidden()
            .bg(self.panel())
            .border_1()
            .border_color(self.selected())
            .rounded_lg()
            .shadow_lg()
            .p_3()
            .child(
                div()
                    .truncate()
                    .text_color(self.accent())
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb_2()
                    .child(title),
            )
            .child(body);
        #[cfg(all(test, windows))]
        let card = card.relative().child(
            canvas(
                |_, _, _| (),
                |bounds, _, w, _| smoke::group_preview::painted(bounds, w),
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
                    .offset(point(px(12.), px(20.)))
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
