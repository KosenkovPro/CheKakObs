use super::*;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;

pub(super) struct Picture {
    pub(super) id: EntityId,
    pub(super) path: String,
    focus: FocusHandle,
}
pub(super) struct History {
    id: EntityId,
    text: Rope,
    trail: reading::TaskTrail,
}

impl Popout {
    pub(super) fn enlarge_picture(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        let Ok(true) = self.desk.read_with(cx, |d, cx| {
            d.window_tab(w.window_handle())
                .is_some_and(|t| t.e.entity_id() == id && !t.e.read(cx).is_composing())
                && d.v.local_media(&path) == Some(vault::LocalMedia::Picture)
        }) else {
            return;
        };
        self.clear_preview(w, cx);
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        self.picture = Some(Picture { id, path, focus });
        cx.notify();
    }
    pub(super) fn close_picture(&mut self, cx: &mut Context<Self>) {
        self.picture = None;
        self.resume_editor = true;
        cx.notify();
    }
    pub(super) fn picture_view(&self, d: &Desk, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let picture = self.picture.as_ref()?;
        Some(
            d.picture_layer(&picture.path)
                .track_focus(&picture.focus)
                .on_click(cx.listener(|p, _, _, cx| p.close_picture(cx))),
        )
    }

    pub(super) fn embed_down(
        &mut self,
        id: EntityId,
        ev: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.embed_press = None;
        if self.field_sheet.is_some()
            || self.picture.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
        {
            return;
        }
        if let Ok(Some(press)) = self.desk.read_with(cx, |d, cx| {
            let t = d.window_tab(w.window_handle())?;
            if !d.workspace.live || t.e.entity_id() != id {
                return None;
            }
            t.window_press(&d.v, ev, cx)
        }) {
            self.embed_press = Some((id, press));
            cx.stop_propagation();
            w.prevent_default();
        }
    }

    pub(super) fn embed_up(
        &mut self,
        id: EntityId,
        ev: &MouseUpEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((source, press)) = self.embed_press.take() else {
            return;
        };
        if source != id
            || self.field_sheet.is_some()
            || self.picture.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
        {
            return;
        }
        cx.stop_propagation();
        w.prevent_default();
        let hit = self.desk.update(cx, |d, cx| {
            let t = d.window_tab(w.window_handle())?;
            if !d.workspace.live || t.e.entity_id() != id {
                return None;
            }
            t.window_release(press, ev, d.workspace.properties, w, cx)
        });
        cx.notify();
        let Ok(Some(hit)) = hit else { return };
        match hit {
            live::WindowHit::Media(press) => {
                let path = press.attachment.media.path.clone();
                let time = press.attachment.media.time;
                self.media_request = std::rc::Rc::new(());
                let anchor = web::WindowAnchor::live(
                    std::rc::Rc::downgrade(&self.media_request),
                    w.window_handle(),
                    self.owner,
                    id,
                    press,
                );
                self.play_window_media(anchor, &path, time, w, cx);
            }
            live::WindowHit::Picture(path) => self.enlarge_picture(path, w, cx),
            live::WindowHit::Mark(at) => {
                if let Ok(result) = self.desk.update(cx, |d, cx| d.toggle_live(id, at, w, cx)) {
                    self.format_error = result.err();
                }
            }
            live::WindowHit::Card(page, live_cards::Action::Link(from, target, mods)) => {
                self.route_embedded_link(
                    Cmd::clicked_link(from, target, mods, false),
                    Some(page),
                    w,
                    cx,
                );
            }
            live::WindowHit::Card(page, live_cards::Action::Task(task)) => {
                self.card_task(id, task, Some(page), None, w, cx);
            }
        }
    }

    pub(super) fn play_window_media(
        &mut self,
        anchor: web::WindowAnchor,
        path: &str,
        time: vault::MediaTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = self.owner.update(cx, |_, main, cx| {
            self.desk.update(cx, |d, cx| -> vault::Result<()> {
                if !anchor.valid(d, cx) || d.move_progress.is_some() || d.review.is_some() {
                    return Err("Исходная вкладка изменилась или недоступна".into());
                }
                match d.v.local_media(path) {
                    Some(vault::LocalMedia::Video) => {
                        d.start_window_video(anchor, path.to_owned(), time, w, cx)
                    }
                    Some(vault::LocalMedia::Audio) => {
                        // Reuse a playing stream when the same fragment is selected elsewhere.
                        if !d.audio.current(path, time) {
                            d.play_audio(Ok(path.to_owned()), time, None, main, cx)?;
                        }
                        if anchor.editing() {
                            d.audio.anchor = None;
                            d.audio.window = Some(anchor.clone());
                        }
                        if vault::mixed_container(path) {
                            d.audio.bind_video_probe(anchor);
                        }
                    }
                    _ => return Err("Вложение недоступно".into()),
                }
                cx.notify();
                Ok(())
            })
        });
        self.format_error = match result {
            Ok(Ok(outcome)) => outcome.err(),
            _ => Some("Главное окно недоступно".into()),
        };
        cx.notify();
    }

    fn card_task(
        &mut self,
        id: EntityId,
        task: vault::Task,
        page: Option<Arc<vault::LiveNotes>>,
        replay: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let prior = self
            .card_history
            .as_ref()
            .and_then(|h| h.trail.live_sources.clone());
        let Some(sources) = page.as_ref().map(|p| &p.sources).or(prior.as_deref()) else {
            return;
        };
        let result = self.owner.update(cx, |_, main, cx| {
            self.desk.update(cx, |d, cx| -> vault::Result<_> {
                let t = d
                    .window_tab(h)
                    .filter(|t| t.e.entity_id() == id)
                    .ok_or("Вкладка изменилась")?;
                let e = t.e.read(cx);
                if !d.workspace.live
                    || t.opening
                    || t.conflict.is_some()
                    || e.is_composing()
                    || page.as_ref().is_some_and(|page| !t.has_live_card(page, cx))
                    || d.v.changed(&t.n.path, &t.n.rev)
                {
                    return Err("Исходная заметка изменилась. Обновите просмотр".into());
                }
                let path = t.n.path.clone();
                let revision = d.v.buffer_revision(&t.n, &e.value())?;
                let editor = t.e.clone();
                let root = (path.as_str(), revision.as_str(), sources);
                let next = d.apply_reader_task(task, root, main, Some(w), cx);
                cx.notify();
                let inverse = next.ok_or_else(|| d.status.clone())?;
                Ok((editor, inverse))
            })
        });
        match result {
            Ok(Ok(Ok((editor, inverse)))) => {
                editor.update(cx, |e, cx| e.focus(w, cx));
                let text = editor.read(cx).text().clone();
                let mut trail = self
                    .card_history
                    .take()
                    .filter(|h| h.id == id && ropes_are_instances(&text, &h.text))
                    .map(|h| h.trail)
                    .unwrap_or_default();
                if let Some(page) = &page {
                    trail.refresh_live(page);
                }
                trail.record(id, replay, inverse, Some(sources));
                self.card_history = Some(History { id, text, trail });
                self.format_error = None;
            }
            Ok(Ok(Err(e))) => self.format_error = Some(e),
            _ => self.format_error = Some("Главное окно недоступно".into()),
        }
        cx.notify();
    }

    pub(super) fn card_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(history) = &self.card_history else {
            return false;
        };
        let Some(key) = hotkeys::chord(&event.keystroke) else {
            return false;
        };
        let redo = match key.as_str() {
            "Ctrl+Z" => false,
            "Ctrl+Y" | "Ctrl+Shift+Z" => true,
            _ => return false,
        };
        let Ok(true) = self.desk.read_with(cx, |d, cx| {
            d.workspace.live
                && d.window_tab(w.window_handle()).is_some_and(|t| {
                    let e = t.e.read(cx);
                    history.id == t.e.entity_id()
                        && e.focus_handle(cx).is_focused(w)
                        && !e.is_composing()
                        && ropes_are_instances(e.text(), &history.text)
                })
        }) else {
            self.card_history = None;
            return false;
        };
        let Some(task) = history.trail.next(history.id, redo).cloned() else {
            return false;
        };
        if !event.is_held {
            self.history_press.claim(&event.keystroke);
            let id = history.id;
            let page = self.desk.read_with(cx, |d, cx| {
                d.window_tab(w.window_handle())?.settled_live_notes(cx)
            });
            if let Ok(Some(page)) = page
                && let Some(h) = &mut self.card_history
            {
                h.trail.refresh_live(&page);
            }
            if self
                .card_history
                .as_ref()
                .and_then(|h| h.trail.next(id, redo))
                .is_some_and(|t| t.same_snapshot(&task))
            {
                self.card_task(id, task, None, Some(redo), w, cx);
            } else {
                self.format_error = Some("История задач изменилась. Действие отменено".into());
                cx.notify();
            }
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }
}
