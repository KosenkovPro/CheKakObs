use super::*;

impl Popout {
    pub(super) fn reader_task(
        &mut self,
        id: EntityId,
        task: vault::Task,
        replay: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(reader) = self.readers.get(&id) else {
            return false;
        };
        if reader.loading
            || reader.after_task.is_some()
            || replay.is_some_and(|redo| {
                !reader
                    .history
                    .next(id, redo)
                    .is_some_and(|next| next.same_snapshot(&task))
            })
            || reader.error.is_some()
            || self.blank.active.is_some()
            || !reader.rows.iter().any(|r| {
                r.task
                    .as_ref()
                    .is_some_and(|shown| shown.same_snapshot(&task))
            })
        {
            return false;
        }
        let h = w.window_handle();
        let root = reader.path.clone();
        let revision = reader.revision.clone();
        let result = self.owner.update(cx, |_, main, cx| {
            self.desk.update(cx, |d, cx| {
                if !d
                    .window_tab(h)
                    .is_some_and(|t| t.e.entity_id() == id && t.n.path == root)
                {
                    return Err("Исходная вкладка закрыта".to_string());
                }
                let next = d.apply_reader_task(
                    task,
                    (&root, &revision, &reader.sources),
                    main,
                    Some(w),
                    cx,
                );
                cx.notify();
                next.ok_or_else(|| d.status.clone())
            })
        });
        self.refresh_reader(w, cx);
        let applied = matches!(&result, Ok(Ok(Ok(_))));
        match result {
            Ok(Ok(Ok(next))) => {
                if let Some(reader) = self.readers.get_mut(&id) {
                    self.format_error = None;
                    reader.section = None;
                    reader.after_task = Some((replay, next));
                }
            }
            Ok(Ok(Err(e))) => self.format_error = Some(e),
            _ => self.format_error = Some("Главное окно недоступно".into()),
        }
        cx.notify();
        applied
    }

    pub(super) fn reader_picture(
        &self,
        d: &Desk,
        i: usize,
        at: usize,
        pic: &vault::Picture,
        cx: &Context<Self>,
    ) -> AnyElement {
        if d.v.is_board(&pic.path) {
            if !d.workspace.canvas {
                return div().text_sm().child(pic.path.clone()).into_any_element();
            }
            let Some((id, r)) = self
                .id
                .and_then(|id| self.readers.get(&id).map(|r| (id, r)))
            else {
                return div().into_any_element();
            };
            let origin = links::Origin::Reading(id, Arc::downgrade(&r.sources));
            let from = pic.link.as_ref().map(|(from, _)| from.clone());
            let path = pic.path.clone();
            return d
                .canvas_embed_card(at, pic)
                .on_click(cx.listener(move |p, e: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    let h = w.window_handle();
                    let Ok(Some(preview)) = p.desk.read_with(cx, |d, cx| {
                        (d.workspace.canvas
                            && d.v.is_board(&path)
                            && origin.current(p, d, h, from.as_ref()?, cx))
                        .then_some(d.workspace.page_preview && e.modifiers().alt)
                    }) else {
                        return;
                    };
                    if preview {
                        let _ = p.desk.update(cx, |d, cx| {
                            d.preview_visit(
                                vault::PreviewTarget::File(path.clone(), None),
                                Some(h),
                                w,
                                cx,
                            )
                        });
                    } else {
                        p.route_from(Cmd::Open(path.clone()), None, None, w, cx);
                    }
                }))
                .into_any_element();
        }
        let path = pic.path.clone();
        let link = pic.link.clone();
        let displayed = self.id.and_then(|id| {
            self.readers
                .get(&id)
                .map(|r| (id, Arc::downgrade(&r.sources)))
        });
        let hover = displayed.clone();
        let hint = d.appearance.language.text(
            "Alt + щелчок · открыть изображение",
            "Alt + click to open image",
        );
        div()
            .id(SharedString::from(format!("reader-picture-{i}-{at}")))
            .max_w_full()
            .cursor_pointer()
            .child(d.pictures.view(pic))
            .when_some(link.clone(), |el, (from, target)| {
                el.tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
                    .on_mouse_move(cx.listener(move |p, e: &MouseMoveEvent, w, cx| {
                        let Some((id, page)) = &hover else { return };
                        let Some(reader) = p.readers.get(id).filter(|r| {
                            p.id == Some(*id) && page.ptr_eq(&Arc::downgrade(&r.sources))
                        }) else {
                            return;
                        };
                        let h = w.window_handle();
                        let _ = p.desk.update(cx, |s, cx| {
                            if let Some(t) = s
                                .window_tab(h)
                                .filter(|t| t.e.entity_id() == *id && reader.current_for(t, cx))
                            {
                                s.reader_link_preview(
                                    t.e.clone(),
                                    Some(h),
                                    page.clone(),
                                    &from,
                                    &target,
                                    e,
                                    cx,
                                );
                            }
                        });
                    }))
            })
            .on_click(cx.listener(move |p, e: &ClickEvent, w, cx| {
                cx.stop_propagation();
                let Some((id, page)) = &displayed else { return };
                if p.id != Some(*id)
                    || !p
                        .readers
                        .get(id)
                        .is_some_and(|r| page.ptr_eq(&Arc::downgrade(&r.sources)))
                {
                    return;
                }
                if let Some(cmd) = reading::linked_picture_cmd(&link, e.modifiers()) {
                    p.route_from(
                        cmd,
                        Some(links::Origin::Reading(*id, page.clone())),
                        None,
                        w,
                        cx,
                    );
                } else {
                    p.enlarge_picture(path.clone(), w, cx);
                }
            }))
            .into_any_element()
    }

    pub(super) fn reader_attachment(
        &self,
        d: &Desk,
        i: usize,
        line: &vault::ReadingLine,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let button = div()
            .id(("reader-attachment", i))
            .px_3()
            .py_2()
            .bg(d.panel())
            .rounded_md()
            .cursor_pointer()
            .hover(|b| b.bg(d.selected()));
        let media = line.media.as_ref()?;
        let path = media.path.clone();
        let time = media.time;
        let label = media.caption.as_deref().unwrap_or(&path);
        if d.audio.current(&path, time) {
            let controls = d.playback_controls(recorder::Bar::Embedded, cx, |p, control, _, cx| {
                // The main window owns asynchronous loading, including seeks.
                // Closing this reader must not strand the shared player.
                let result = p.owner.update(cx, |_, main, cx| {
                    p.desk
                        .update(cx, |d, cx| d.control_playback(control, main, cx))
                });
                p.format_error = match result {
                    Ok(Ok(outcome)) => outcome.err(),
                    _ => Some("Главное окно недоступно".into()),
                };
                cx.notify();
            });
            return Some(
                div()
                    .id(("reader-audio", i))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .bg(d.panel())
                    .rounded_lg()
                    .border_1()
                    .border_color(d.selected())
                    .p_2()
                    .child(
                        div()
                            .text_sm()
                            .truncate()
                            .child(format!("{label}{}", time.fragment())),
                    )
                    .child(controls)
                    .into_any_element(),
            );
        }
        let action = match d.v.local_media(&path) {
            Some(vault::LocalMedia::Video) => "▶ Видео",
            Some(vault::LocalMedia::Audio) => "Воспроизвести",
            _ => "Недоступно",
        };
        let error = d.audio.playback_error(&path, time).map(str::to_owned);
        let source = self.id.and_then(|id| {
            self.readers
                .get(&id)
                .map(|r| (id, Arc::downgrade(&r.sources)))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    button
                        .child(format!("{action} · {label}{}", time.fragment()))
                        .on_click(cx.listener(move |p, _, w, cx| {
                            cx.stop_propagation();
                            let Some((id, generation)) = &source else {
                                return;
                            };
                            let Some(reader) = p.readers.get(id).filter(|r| {
                                p.id == Some(*id)
                                    && p.blank.active.is_none()
                                    && !r.loading
                                    && r.error.is_none()
                                    && generation.ptr_eq(&Arc::downgrade(&r.sources))
                            }) else {
                                return;
                            };
                            let Some(line) = reader.rows.get(i) else {
                                return;
                            };
                            p.media_request = std::rc::Rc::new(());
                            let Some(anchor) = web::WindowAnchor::new(
                                std::rc::Rc::downgrade(&p.media_request),
                                w.window_handle(),
                                *id,
                                i,
                                line,
                                generation.clone(),
                            ) else {
                                return;
                            };
                            p.play_window_media(anchor, &path, time, w, cx);
                        })),
                )
                .when_some(error, |b, error| b.child(div().text_sm().child(error)))
                .into_any_element(),
        )
    }
}
