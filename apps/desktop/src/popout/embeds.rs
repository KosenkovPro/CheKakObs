use super::*;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;

pub(super) struct Picture {
    pub(super) id: EntityId,
    pub(super) path: String,
    focus: FocusHandle,
    pub(super) viewport: std::rc::Rc<media_window::Viewport>,
}
pub(super) struct History {
    id: EntityId,
    text: Rope,
    trail: reading::TaskTrail,
}

impl Popout {
    pub(crate) fn enlarge_picture(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        let Ok(true) = self.desk.read_with(cx, |d, cx| {
            d.window_tab(w.window_handle())
                .is_some_and(|t| t.e.entity_id() == id && !t.e.read(cx).is_composing())
                && d.v.local_media(&path) == Some(vault::LocalMedia::Picture)
        }) else {
            return;
        };
        self.clear_preview(w, cx);
        self.install_picture(id, path, w, cx);
    }

    pub(crate) fn open_block_picture(
        &mut self,
        id: EntityId,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.owns_picture(id) || self.picture.is_some() {
            return;
        }
        if self.blank.active.is_none() {
            self.enlarge_picture(path, w, cx);
        } else if self
            .desk
            .read_with(cx, |d, _| {
                d.v.local_media(&path) == Some(vault::LocalMedia::Picture)
                    && d.visible_link_editor(id, Some(w.window_handle())).is_some()
            })
            .unwrap_or(false)
        {
            self.clear_preview(w, cx);
            self.install_picture(id, path, w, cx);
        }
    }

    pub(super) fn install_picture(
        &mut self,
        id: EntityId,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        self.picture = Some(Picture {
            id,
            path,
            focus,
            viewport: Default::default(),
        });
        cx.notify();
    }
    pub(super) fn close_picture(&mut self, cx: &mut Context<Self>) {
        self.picture = None;
        if self.blank.active.is_some() {
            self.link_focus = None;
        }
        self.resume_editor = true;
        cx.notify();
    }
    pub(super) fn picture_view(&self, d: &Desk, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let picture = self.picture.as_ref()?;
        let detach = d.picture_detach_button(&picture.path, cx, |p, w, cx| {
            p.detach_note_picture(w, cx);
        });
        Some(
            d.picture_layer(&picture.path, &picture.viewport, detach)
                .track_focus(&picture.focus)
                .on_click(cx.listener(|p, _, _, cx| p.close_picture(cx))),
        )
    }

    // Desk also checks the active slot and the editor on each side of the transfer.
    fn owns_picture(&self, id: EntityId) -> bool {
        if self.blank.active.is_some() {
            self.link_focus == Some(id)
        } else {
            self.id == Some(id)
        }
    }

    pub(super) fn detach_note_picture(&self, w: &Window, cx: &mut Context<Self>) -> bool {
        let Some(picture) = self.picture.as_ref() else {
            return false;
        };
        if !self.owns_picture(picture.id) {
            return false;
        }
        let origin = media_window::NoteOrigin {
            window: w.window_handle(),
            editor: picture.id,
            popout: cx.weak_entity(),
        };
        self.owner
            .update(cx, |_, main, cx| {
                self.desk
                    .update(cx, |d, cx| {
                        d.detach_from_note(&picture.path, &picture.viewport, origin, main, cx)
                    })
                    .unwrap_or(false)
            })
            .unwrap_or(false)
    }

    pub(crate) fn finish_picture_move(
        &mut self,
        id: EntityId,
        path: &str,
        view: &std::rc::Rc<media_window::Viewport>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.owns_picture(id)
            || !self.picture.as_ref().is_some_and(|p| {
                p.id == id && p.path == path && std::rc::Rc::ptr_eq(&p.viewport, view)
            })
        {
            return false;
        }
        self.close_picture(cx);
        true
    }

    // The owner is already updating Desk. Avoid reading it again from this window.
    pub(crate) fn receive_picture(
        &mut self,
        id: EntityId,
        path: String,
        view: &media_window::Viewport,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.owns_picture(id)
            || self.blank.quick.is_some()
            || self.picture.is_some()
            || self.field_sheet.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
            || self.search.input.read(cx).is_composing()
            || self.blank.input.read(cx).is_composing()
        {
            return false;
        }
        self.install_picture(id, path, w, cx);
        self.picture.as_ref().unwrap().viewport.copy_from(view);
        w.activate_window();
        true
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
        if ev.button == MouseButton::Right
            && self
                .desk
                .update(cx, |d, cx| {
                    d.window_tab(w.window_handle()).is_some_and(|t| {
                        t.e.entity_id() == id && t.surface().card_menu(d, ev, w, cx)
                    })
                })
                .unwrap_or(false)
        {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if let Ok(Some(press)) = self.desk.read_with(cx, |d, cx| {
            let t = d.window_tab(w.window_handle())?;
            if !d.live_for(id) || t.e.entity_id() != id {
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
            if !d.live_for(id) || t.e.entity_id() != id {
                return None;
            }
            t.window_release(press, ev, d.workspace.properties, w, cx)
        });
        cx.notify();
        let Ok(Some(hit)) = hit else { return };
        self.activate_window_hit(id, hit, w, cx);
    }

    pub(super) fn activate_window_hit(
        &mut self,
        id: EntityId,
        hit: live::WindowHit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                    press.row,
                    press.attachment,
                );
                self.play_window_media(anchor, &path, time, w, cx);
            }
            live::WindowHit::Picture(path)
            | live::WindowHit::Card(_, live_cards::Action::Picture(path)) => {
                let window = w.window_handle();
                if self
                    .desk
                    .read_with(cx, |d, _| d.v.is_board(&path))
                    .unwrap_or(false)
                {
                    let _ = self.desk.update(cx, |d, cx| {
                        if d.workspace.canvas && d.workspace.page_preview {
                            let _ = d.preview_visit(
                                vault::PreviewTarget::File(path, None),
                                Some(window),
                                w,
                                cx,
                            );
                        }
                    });
                } else {
                    self.enlarge_picture(path, w, cx);
                }
            }
            live::WindowHit::PictureLink(cmd) => self.route_embedded_link(cmd, None, w, cx),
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
            live::WindowHit::Card(
                page,
                live_cards::Action::Fold {
                    card,
                    row,
                    collapsed,
                    nested,
                },
            ) => {
                let _ = self.desk.update(cx, |d, cx| {
                    d.fold_card_block(
                        id,
                        Some(w.window_handle()),
                        &page,
                        card,
                        row,
                        collapsed,
                        nested,
                        cx,
                    )
                });
                cx.notify();
            }
            live::WindowHit::Card(page, live_cards::Action::Page { card, from, to }) => {
                let _ = self.desk.update(cx, |d, cx| {
                    d.turn_card_page(id, Some(w.window_handle()), &page, card, from, to, cx)
                });
                cx.notify();
            }
            live::WindowHit::Card(page, live_cards::Action::Marker(marker, toggle)) => {
                self.card_marker(id, page, marker, toggle, w, cx);
            }
            live::WindowHit::Card(page, live_cards::Action::Task(task)) => {
                self.card_task(id, task, Some(page), None, w, cx);
            }
        }
    }

    pub(super) fn card_marker(
        &mut self,
        id: EntityId,
        page: Arc<vault::LiveNotes>,
        marker: crate::live_cards::Target,
        toggle: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let origin = marker.origin.clone();
        let current = move |d: &Desk, cx: &App| {
            d.live_for(id)
                && d.window_tab(h).is_some_and(|t| {
                    t.e.entity_id() == id
                        && !t.opening
                        && t.conflict.is_none()
                        && t.has_live_card(&page, cx)
                        && d.current_link_origin(&t.n.path, &marker.origin.path, &page.sources, cx)
                })
        };
        match marker.kind {
            crate::live_cards::Destination::Tag(tag) => {
                if self.desk.read_with(cx, current).unwrap_or(false) {
                    self.search_tag(&tag, toggle, w, cx);
                }
            }
            crate::live_cards::Destination::Source(row, action) => {
                let owner = self.owner;
                let desk = self.desk.clone();
                let view = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |_, main, cx| {
                        let _ = desk.update(cx, |d, cx| {
                            if !current(d, cx)
                                || !view
                                    .read_with(cx, |p, _| {
                                        p.id == Some(id)
                                            && p.blank.active.is_none()
                                            && !p.readers.contains_key(&id)
                                    })
                                    .unwrap_or(false)
                            {
                                return;
                            }
                            let result = d.card_source_action(
                                reading::source::Location::Window(h),
                                &origin,
                                row,
                                marker.table.as_ref(),
                                marker.code.as_deref(),
                                action,
                                main,
                                cx,
                            );
                            let _ = view.update(cx, |p, cx| {
                                p.format_error = result.err();
                                cx.notify()
                            });
                            cx.notify();
                        });
                    });
                });
            }
        }
    }

    pub(crate) fn play_mirror_embed(
        &mut self,
        target: crate::mcp_session::embeds::Target,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(attachment) = target.live else {
            return false;
        };
        let h = w.window_handle();
        let id = target.editor.entity_id();
        if self.link_focus != Some(id)
            || self.blank.active.is_none()
            || self.picture.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
            || self.field_sheet.is_some()
            || self.blank.quick.is_some()
            || self.blank.input.read(cx).is_composing()
            || self.search.input.read(cx).is_composing()
            || cx.has_active_drag()
            || !self
                .desk
                .read_with(cx, |d, cx| {
                    !d.jump_busy(cx)
                        && !d.mcp_dialog_open()
                        && attachment.mirror_id() == Some(id)
                        && attachment.valid_window(d, h, cx)
                })
                .unwrap_or(false)
        {
            return false;
        }
        attachment.reveal(&target.editor, cx);
        self.media_request = std::rc::Rc::new(());
        let anchor = web::WindowAnchor::live(
            std::rc::Rc::downgrade(&self.media_request),
            h,
            self.owner,
            id,
            target.row,
            attachment,
        );
        self.play_window_media(anchor, &target.path, target.time, w, cx)
    }

    pub(super) fn play_window_media(
        &mut self,
        anchor: web::WindowAnchor,
        path: &str,
        time: vault::MediaTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
                        d.audio.anchor = None;
                        d.audio.window = anchor.editing().then(|| anchor.clone());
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
        self.format_error.is_none()
    }

    pub(super) fn card_trail(&self, t: &Tab, cx: &App) -> Option<&reading::TaskTrail> {
        self.card_history
            .as_ref()
            .filter(|h| {
                h.id == t.e.entity_id() && ropes_are_instances(t.e.read(cx).text(), &h.text)
            })
            .map(|h| &h.trail)
    }

    pub(super) fn card_task(
        &mut self,
        id: EntityId,
        task: vault::Task,
        page: Option<Arc<vault::LiveNotes>>,
        replay: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let h = w.window_handle();
        let prior = self
            .card_history
            .as_ref()
            .and_then(|h| h.trail.live_sources.clone());
        let Some(sources) = page.as_ref().map(|p| &p.sources).or(prior.as_deref()) else {
            return false;
        };
        let result = self.owner.update(cx, |_, main, cx| {
            self.desk.update(cx, |d, cx| -> vault::Result<_> {
                let t = d
                    .window_tab(h)
                    .filter(|t| t.e.entity_id() == id)
                    .ok_or("Вкладка изменилась")?;
                let e = t.e.read(cx);
                if !d.live_for(id)
                    || t.opening
                    || t.conflict.is_some()
                    || e.is_composing()
                    || replay.is_some_and(|redo| {
                        !self
                            .card_trail(t, cx)
                            .and_then(|trail| trail.next(id, redo))
                            .is_some_and(|step| step.same_snapshot(&task))
                    })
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
        let applied = matches!(&result, Ok(Ok(Ok(_))));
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
        applied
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
            d.live_for(history.id)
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

impl Popout {
    pub(super) fn mcp_embeds(
        &mut self,
        id: EntityId,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use crate::mcp_session::embeds::ResultPage;
        if self.id != Some(id)
            || self.blank.active.is_some()
            || self.field_sheet.is_some()
            || self.palette.is_some()
            || self.picture.is_some()
            || self.link_choice.is_some()
            || self.search.input.read(cx).is_composing()
        {
            return Err("Focus the note and finish current input first");
        }
        let h = w.window_handle();
        let outcome = self
            .desk
            .read_with(cx, |d, cx| {
                let t = d
                    .window_tab(h)
                    .filter(|t| t.e.entity_id() == id)
                    .ok_or("Window note changed")?;
                let reader = match self.readers.get(&id) {
                    Some(r) if r.current_for(t, cx) => Some((r.rows.as_slice(), &r.sources)),
                    Some(_) => return Err("Wait for reader refresh"),
                    None => None,
                };
                let result = d.media_catalog(
                    t,
                    t.surface(),
                    None,
                    reader,
                    self.readers.get(&id).map(|r| &r.pdf_pages),
                    name,
                    a,
                    cx,
                )?;
                if let ResultPage::Open(target) | ResultPage::PreviewMedia(target) = &result
                    && let Some(live) = &target.live
                    && !live.valid_window(d, h, cx)
                {
                    return Err("Move the caret outside the embed and refresh Live Preview");
                }
                Ok(result)
            })
            .map_err(|_| "Owner closed")??;
        let target = match outcome {
            ResultPage::List(page) => return Ok(page),
            ResultPage::Pdf(pdf) => {
                if let Some(slot) = &pdf.slot {
                    pdf.reveal_live(cx);
                    if let Some(action) = pdf.action {
                        let host = crate::pdf::InlineHost::Editor(std::rc::Rc::downgrade(slot));
                        self.desk
                            .update(cx, |d, cx| host.activate(d, &pdf.target, action, w, cx))
                            .map_err(|_| "Owner closed")?;
                    }
                } else {
                    let reader = self.readers.get_mut(&id).ok_or("Reader closed")?;
                    Desk::reveal_reading_row(&mut reader.rows, pdf.row);
                    reader.scroll.remember_folds(&reader.rows);
                    reader.scroll.scroll_to_top_of_item(pdf.row);
                    if let Some(action) = pdf.action {
                        self.run_reader_pdf(id, pdf.row, pdf.target, action, w, cx)
                    }
                }
                cx.notify();
                return Ok(serde_json::json!({"dispatched":true,"kind":"pdf"}));
            }
            ResultPage::Canvas { row, path, marker } => {
                if let Some(at) = marker {
                    let editor = self
                        .desk
                        .read_with(cx, |d, _| d.window_tab(h).map(|t| t.e.clone()))
                        .ok()
                        .flatten()
                        .ok_or("Window note changed")?;
                    live::video::reveal_embed(at, &editor, cx);
                } else {
                    let reader = self.readers.get_mut(&id).ok_or("Reader closed")?;
                    Desk::reveal_reading_row(&mut reader.rows, row);
                    reader.scroll.remember_folds(&reader.rows);
                    reader.scroll.scroll_to_top_of_item(row);
                }
                cx.notify();
                match a["operation"].as_str() {
                    Some("reveal") => {}
                    Some("preview") => {
                        return self
                            .desk
                            .update(cx, |d, cx| {
                                d.preview_visit(
                                    vault::PreviewTarget::File(path, None),
                                    Some(h),
                                    w,
                                    cx,
                                )
                            })
                            .map_err(|_| "Owner closed")?;
                    }
                    _ => self.route_from(Cmd::Open(path), None, None, w, cx),
                }
                return Ok(serde_json::json!({"dispatched":true,"kind":"canvas"}));
            }
            ResultPage::Picture { row, path, marker } => {
                if let Some(marker) = marker {
                    self.desk
                        .read_with(cx, |d, _| d.window_tab(h).map(|t| t.e.clone()))
                        .ok()
                        .flatten()
                        .map(|editor| live::video::reveal_embed(marker, &editor, cx))
                        .ok_or("Window note changed")?;
                } else {
                    let reader = self.readers.get_mut(&id).ok_or("Reader closed")?;
                    Desk::reveal_reading_row(&mut reader.rows, row);
                    reader.scroll.remember_folds(&reader.rows);
                    reader.scroll.scroll_to_top_of_item(row);
                }
                self.enlarge_picture(path, w, cx);
                if self.picture.is_none() {
                    return Err("Cannot open picture");
                }
                return Ok(serde_json::json!({"dispatched":true,"kind":"image"}));
            }
            ResultPage::PreviewMedia(target) => {
                return self
                    .desk
                    .update(cx, |d, cx| {
                        d.preview_visit(
                            vault::PreviewTarget::Media(target.path, target.time),
                            Some(h),
                            w,
                            cx,
                        )
                    })
                    .map_err(|_| "Owner closed")?;
            }
            ResultPage::Open(target) => target,
        };
        self.media_request = std::rc::Rc::new(());
        let request = std::rc::Rc::downgrade(&self.media_request);
        let anchor = if let Some(live) = target.live {
            live.reveal(&target.editor, cx);
            web::WindowAnchor::live(request, h, self.owner, id, target.row, live)
        } else {
            let reader = self.readers.get_mut(&id).ok_or("Reader closed")?;
            Desk::reveal_reading_row(&mut reader.rows, target.row);
            reader.scroll.remember_folds(&reader.rows);
            reader.scroll.scroll_to_top_of_item(target.row);
            web::WindowAnchor::new(
                request,
                h,
                id,
                target.row,
                &reader.rows[target.row],
                Arc::downgrade(&reader.sources),
            )
            .ok_or("Reading source changed")?
        };
        self.play_window_media(anchor, &target.path, target.time, w, cx);
        if self.format_error.is_some() {
            return Err("Embedded media unavailable");
        }
        Ok(serde_json::json!({"dispatched":true}))
    }
}
