use super::*;
use std::cell::Cell;
mod window;
pub(crate) use window::WindowAnchor;

#[derive(Clone)]
pub(crate) struct Anchor {
    pane: PaneTarget,
    row: usize,
    editor: Option<Rc<live::video::Attachment>>,
    generation: std::sync::Weak<vault::ReadingSources>,
}
impl Anchor {
    pub(crate) fn new(desk: &Desk, pane: PaneTarget, row: usize) -> Option<Self> {
        Some(Self {
            pane,
            row,
            editor: None,
            generation: Arc::downgrade(desk.generation(pane)?),
        })
    }
    pub(crate) fn editor(pane: PaneTarget, row: usize, video: Rc<live::video::Attachment>) -> Self {
        Self {
            pane,
            row,
            editor: Some(video),
            generation: std::sync::Weak::new(),
        }
    }
    fn valid(&self, s: &Desk, cx: &App) -> bool {
        if let Some(video) = &self.editor {
            return video.valid(s, self.pane, cx);
        }
        s.generation(self.pane)
            .is_some_and(|g| self.generation.ptr_eq(&Arc::downgrade(g)))
            && match self.pane {
                PaneTarget::Active => !s.special_view() && s.graph.is_none() && s.preview(),
                other => other.pane(s).is_some_and(|p| p.state.reading),
            }
    }
}

pub(super) struct Player<A = Anchor> {
    pub(super) page: Page,
    anchor: A,
    rect: Rc<Cell<Option<[i32; 4]>>>,
    pub(super) shown: Rc<Cell<bool>>,
}

impl Desk {
    // Distinguish repeated embeds of the same fragment, even across windows.
    pub(crate) fn embed_player_rows(
        &self,
        editor: EntityId,
        reader: Option<&Arc<vault::ReadingSources>>,
        cx: &App,
    ) -> (Option<(usize, String)>, Option<usize>) {
        let local = |anchor: &Anchor| {
            let same = match (&anchor.editor, reader) {
                (Some(attachment), None) => attachment.editor_id() == editor,
                (None, Some(page)) => {
                    anchor.generation.ptr_eq(&Arc::downgrade(page))
                        && self
                            .live_views()
                            .any(|v| v.target == anchor.pane && v.e.entity_id() == editor)
                }
                _ => false,
            };
            (same && anchor.valid(self, cx)).then_some(anchor.row)
        };
        let video = self
            .web
            .inline
            .as_ref()
            .and_then(|p| Some((local(&p.anchor)?, p.page.player_id.to_string())))
            .or_else(|| {
                self.web.windows.values().find_map(|p| {
                    Some((
                        p.anchor.player_row(editor, reader, self, cx)?,
                        p.page.player_id.to_string(),
                    ))
                })
            });
        let audio = self.audio.anchor.as_ref().and_then(local).or_else(|| {
            self.audio
                .window
                .as_ref()?
                .player_row(editor, reader, self, cx)
        });
        (video, audio)
    }

    pub(crate) fn play_inline(
        &mut self,
        anchor: Anchor,
        path: String,
        time: vault::MediaTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !anchor.valid(self, cx) {
            return;
        }
        let page = self.start_page(String::new(), Some(path), time, w, cx);
        self.web.inline = Some(Player {
            page,
            anchor,
            rect: Rc::default(),
            shown: Rc::default(),
        });
        cx.notify();
    }
    pub(crate) fn inline_player(
        &self,
        pane: PaneTarget,
        row: usize,
        media: &vault::MediaEmbed,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let path = media.path.as_str();
        let time = media.time;
        let player = self.web.inline.as_ref()?;
        if player.anchor.row != row
            || player.anchor.pane != pane
            || player.page.video.as_deref() != Some(path)
            || !player.page.time.same_selection(time)
            || !player.anchor.valid(self, cx)
        {
            return None;
        }
        Some(self.inline_panel_video(player, media, None, cx))
    }
    fn inline_panel_video<A>(
        &self,
        player: &Player<A>,
        media: &vault::MediaEmbed,
        window: Option<(AnyWindowHandle, AnyWindowHandle)>,
        cx: &Context<Self>,
    ) -> Div {
        let time = media.time;
        let label = media.caption.as_deref().unwrap_or(&media.path);
        let mut bar = div().flex().gap_2().items_center().text_sm().child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .child(format!("{label}{}", time.fragment())),
        );
        let lang = self.appearance.language;
        bar = bar.children(player.page.timestamp_button(cx.weak_entity(), lang));
        for (id, label, expand) in [
            ("expand-video", lang.text("Во вкладку", "Open in tab"), true),
            ("close-video", lang.text("Закрыть", "Close"), false),
        ] {
            if expand
                && window.is_some()
                && player.page.browser.is_none()
                && player.page.portable.is_none()
            {
                continue;
            }
            let target = Rc::downgrade(&player.page.life);
            bar = bar.child(
                div()
                    .id(id)
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(self.accent())
                    .hover(|s| s.bg(rgba(0x88888830)))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if let Some((child, owner)) = window {
                            s.window_video_action(child, owner, target.clone(), expand, cx);
                            return;
                        }
                        s.inline_video_action(&target, expand, w, cx);
                    })),
            );
        }
        let rect = player.rect.clone();
        let (width, height) = media.size.unwrap_or((720, None));
        let ratio = height.map_or(16. / 9., |h| width as f32 / h as f32);
        let body = div()
            .relative()
            .w_full()
            .max_w(px(width.max(128) as f32))
            .aspect_ratio(ratio)
            .min_h(px(90.))
            .max_h(px(720.))
            .bg(rgb(0x111111))
            .flex()
            .justify_center()
            .items_center()
            .text_color(rgb(0xeeeeee))
            .child(player.page.message.clone())
            .when_some(player.page.portable.as_ref(), |d, p| d.child(p.view(lang)))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let visible = bounds.intersect(&w.content_mask().bounds);
                        if visible.size.width >= px(128.) && visible.size.height >= px(90.) {
                            let scale =
                                |v: Pixels| (f32::from(v) * w.scale_factor()).round() as i32;
                            rect.set(Some([
                                scale(visible.left()),
                                scale(visible.top()),
                                scale(visible.right()),
                                scale(visible.bottom()),
                            ]));
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        div()
            .flex()
            .flex_col()
            .p_2()
            .gap_1()
            .min_w_0()
            .rounded_lg()
            .bg(self.panel())
            .child(bar)
            .child(body)
            .children(player.page.video_bar(lang))
    }

    pub(crate) fn editor_audio_row(&self, pane: PaneTarget, cx: &App) -> Option<usize> {
        let anchor = self.audio.anchor.as_ref()?;
        let source = anchor.editor.as_ref()?;
        (anchor.pane == pane
            && self.audio.current(&source.media.path, source.media.time)
            && anchor.valid(self, cx))
        .then_some(anchor.row)
    }

    pub(crate) fn editor_video_slot(
        &self,
        pane: PaneTarget,
        cx: &App,
    ) -> Option<(usize, u32, u32)> {
        let anchor = &self.web.inline.as_ref()?.anchor;
        let video = anchor.editor.as_ref()?;
        if anchor.pane != pane || !anchor.valid(self, cx) {
            return None;
        }
        Some(video.slot(anchor.row))
    }
    pub(crate) fn editor_media_panel(
        &self,
        pane: PaneTarget,
        row: usize,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(media) = self
            .web
            .inline
            .as_ref()
            .and_then(|p| p.anchor.editor.as_ref())
            && let Some(view) = self.inline_player(pane, row, &media.media, cx)
        {
            return Some(view.into_any_element());
        }
        (self.editor_audio_row(pane, cx) == Some(row)).then(|| {
            div()
                .id(("live-audio", row))
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .child(self.audio_bar(true, cx))
                .into_any_element()
        })
    }
    pub(crate) fn validate_inline_video(&mut self, cx: &App) {
        if self
            .audio
            .anchor
            .as_ref()
            .is_some_and(|a| !a.valid(self, cx))
        {
            self.audio.anchor = None;
        }
        if self
            .web
            .inline
            .as_ref()
            .is_some_and(|p| !p.anchor.valid(self, cx))
            && let Some(old) = self.web.inline.take()
        {
            old.page.hide();
        }
    }

    // The native child window is not clipped by GPUI. Commit the intersection
    // after all readers have painted. Folded and offscreen rows produce no rect.
    pub(crate) fn present_inline_video(&self) -> Option<AnyElement> {
        let player = self.web.inline.as_ref()?;
        let covered = !player.page.message.is_empty()
            || self.mark_edit.is_some()
            || self.picker.is_some()
            || self.manager.is_some()
            || self.zoom.is_some()
            || self.tab_menu
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.slides.is_some()
            || self.pairing.is_some()
            || self.clip.is_some()
            || self.proposal.is_some()
            || self.publish.is_some()
            || self.hover.is_some()
            || self.wiki.popup.is_some()
            || self.rename.is_some()
            || self.deleting.is_some();
        player.present(covered)
    }
}
impl<A> Player<A> {
    fn present(&self, covered: bool) -> Option<AnyElement> {
        let player = self;
        let rect = player.rect.clone();
        let shown = player.shown.clone();
        rect.set(None);
        let covered = covered || !player.page.message.is_empty();
        if let Some(portable) = &player.page.portable {
            let pause = portable.pause_on_hide();
            return Some(
                canvas(
                    |_, _, _| (),
                    move |_, _, _, _| {
                        let visible = rect.take().is_some() && !covered;
                        if shown.replace(visible) && !visible {
                            pause()
                        }
                    },
                )
                .absolute()
                .inset_0()
                .into_any_element(),
            );
        }
        #[cfg(not(windows))]
        return None;
        #[cfg(windows)]
        {
            let view = player.page.browser.clone()?;
            Some(
                canvas(
                    |_, _, _| (),
                    move |_, _, _, _| {
                        let target = rect.take().filter(|_| !covered);
                        if shown.replace(target.is_some()) && target.is_none() {
                            view.pause_video();
                        }
                        view.place(target);
                    },
                )
                .absolute()
                .inset_0()
                .into_any_element(),
            )
        }
    }
}

impl Desk {
    pub(super) fn inline_video_action(
        &mut self,
        target: &std::rc::Weak<()>,
        expand: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.web.inline.as_ref().is_some_and(|p| {
            target.ptr_eq(&Rc::downgrade(&p.page.life)) && (!expand || p.anchor.valid(self, cx))
        }) {
            return false;
        }
        if expand && !self.sync(w, cx) {
            return false;
        }
        let Some(old) = self.web.inline.take() else {
            return false;
        };
        old.page.hide();
        if expand {
            let id = self.web.items.len();
            self.web.items.push(old.page);
            self.select_web(id, w, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn control_embed(
        &mut self,
        player: u64,
        expand: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(p) = self
            .web
            .inline
            .as_ref()
            .filter(|p| p.page.player_id == player)
        {
            let target = Rc::downgrade(&p.page.life);
            return self.inline_video_action(&target, expand, w, cx);
        }
        let Some(p) = self
            .web
            .windows
            .values()
            .find(|p| p.page.player_id == player)
        else {
            return false;
        };
        if expand
            && (!p.anchor.valid(self, cx)
                || (p.page.browser.is_none() && p.page.portable.is_none()))
        {
            return false;
        }
        self.window_video_action(
            p.anchor.window,
            w.window_handle(),
            Rc::downgrade(&p.page.life),
            expand,
            cx,
        );
        true
    }
}
