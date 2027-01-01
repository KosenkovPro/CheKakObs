use super::*;
use std::rc::Weak;

struct Detached {
    desk: WeakEntity<Desk>,
    owner: AnyWindowHandle,
    key: Weak<()>,
    focus: FocusHandle,
}
impl Tabs {
    pub(crate) fn locate(&self, key: &Weak<()>) -> Option<usize> {
        self.items
            .iter()
            .position(|p| key.ptr_eq(&Rc::downgrade(&p.life)))
    }
}
impl Desk {
    pub(crate) fn detach_web(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.web.active else { return };
        self.detach_page(i, w, cx)
    }
    pub(super) fn detach_page(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.can_open_attachment_window(i) {
            if let Err(message) = self.open_attachment_window(i, w, cx) {
                self.status = message;
                cx.notify();
            }
            return;
        }
        self.detach_with_mode(i, false, w, cx)
    }
    pub(super) fn video_fullscreen(
        &mut self,
        i: usize,
        enabled: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.web.items.get(i).filter(|p| p.is_video() && !p.opening) else {
            return;
        };
        if let Some(host) = p.host {
            let _ = host.update(cx, |_, window, _| {
                if window.is_fullscreen() != enabled {
                    window.toggle_fullscreen();
                }
                window.activate_window();
                window.refresh();
            });
        } else if enabled {
            self.detach_with_mode(i, true, w, cx);
        }
    }
    fn detach_with_mode(
        &mut self,
        i: usize,
        fullscreen: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.web.items.get_mut(i) else {
            return;
        };
        if let Some(host) = p.host {
            cx.defer(move |cx| {
                let _ = host.update(cx, |_, w, _| w.activate_window());
            });
            return;
        }
        if p.suspended || p.opening || (!p.text_only && p.browser.is_none() && p.portable.is_none())
        {
            return;
        }
        let Some((display_id, bounds)) = placement::restore(
            p.window_placement.as_ref(),
            crate::placement::parent_display(w, cx),
            [940., 660.],
            cx,
        ) else {
            self.status = "Второй экран недоступен".into();
            cx.notify();
            return;
        };
        p.opening = true;
        let key = Rc::downgrade(&p.life);
        let owner = w.window_handle();
        let desk = cx.weak_entity();
        let target = key.clone();
        let title = if p.video.is_some() {
            format!("{} — CheKakObs", p.title)
        } else {
            "Веб-просмотр — CheKakObs".to_owned()
        };
        let options = WindowOptions {
            app_id: Some(crate::APP_ID.into()),
            display_id,
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let cli_focus = self.cli_focus.clone();
        let pending = cx.open_window(options, move |w, cx| {
            let view = cx.new(|cx| {
                cli_focus.track(w, cx);
                if let Some(parent) = desk.upgrade() {
                    cx.observe(&parent, |_, _, cx| cx.notify()).detach();
                    let handle = w.window_handle();
                    cx.observe_release(&parent, move |_, _, cx| {
                        cx.defer(move |cx| {
                            let _ = handle.update(cx, |_, w, _| w.remove_window());
                        });
                    })
                    .detach();
                }
                cx.observe_window_activation(w, |_: &mut Detached, w, cx| {
                    if w.is_window_active() {
                        cx.notify();
                    }
                })
                .detach();
                let focus = cx.focus_handle();
                focus.focus(w, cx);
                Detached {
                    focus,
                    desk,
                    owner,
                    key: target,
                }
            });
            let weak = view.downgrade();
            w.on_window_should_close(cx, move |w, cx| {
                weak.update(cx, |s, cx| s.return_page(w.window_handle(), false, cx))
                    .unwrap_or(true)
            });
            cx.new(|cx| Root::new(view, w, cx))
        });
        cx.spawn(async move |desk, cx| {
            let result = pending.await;
            let _ = desk.update(cx, |s, cx| {
                let Some(i) = s.web.locate(&key) else {
                    if let Ok(handle) = result {
                        let _ = handle.update(cx, |_, w, _| w.remove_window());
                    }
                    return;
                };
                let p = &mut s.web.items[i];
                p.opening = false;
                cx.notify();
                let Ok(handle) = result else {
                    p.message = s
                        .appearance
                        .language
                        .text(
                            "Не удалось открыть окно. Страница оставлена во вкладке.",
                            "Could not open a window. Page kept in a tab.",
                        )
                        .into();
                    s.status = p.message.clone();
                    return;
                };
                let _ = handle.update(cx, |_, w, cx| {
                    p.window_placement =
                        placement::capture(w, cx).or_else(|| p.window_placement.take());
                    if p.text_only || p.portable.is_some() {
                        #[cfg(unix)]
                        if let Some(surface) = &p.visual.surface
                            && !surface.transfer(w)
                        {
                            p.message = "WebKit · не удалось перенести представление".into();
                            w.remove_window();
                            return;
                        }
                        p.find = None;
                        p.host = Some(w.window_handle());
                        if fullscreen && !w.is_fullscreen() {
                            w.toggle_fullscreen();
                        }
                        return;
                    }
                    #[cfg(windows)]
                    if let Some(view) = &p.browser {
                        match view.attach(w) {
                            Ok(()) => {
                                p.find = None;
                                p.host = Some(w.window_handle());
                                if fullscreen && !w.is_fullscreen() {
                                    w.toggle_fullscreen();
                                }
                                return;
                            }
                            Err(e) => p.message = format!("WebView2 · {e}"),
                        }
                    }
                    w.remove_window();
                });
                if p.host.is_none() {
                    p.window_placement = None;
                    let caption = s.appearance.language.text(
                        "Не удалось перенести вкладку в окно",
                        "Could not move tab to window",
                    );
                    s.status = format!(
                        "{caption} · {}",
                        super::messages::display(&p.message, s.appearance.language)
                    );
                }
            });
        })
        .detach();
    }

    pub(super) fn dock_web(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.finish_web_window(i, true, w, cx);
    }

    pub(super) fn finish_web_window(
        &mut self,
        i: usize,
        reveal: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.web.items[i].host else {
            return;
        };
        if self.reattach_web(i, host, reveal, w, cx) {
            cx.defer(move |cx| {
                let _ = host.update(cx, |_, w, _| w.remove_window());
            });
        }
    }

    fn reattach_web(
        &mut self,
        i: usize,
        host: AnyWindowHandle,
        reveal: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let p = &mut self.web.items[i];
        if p.host != Some(host) {
            return true;
        }
        cx.notify();
        #[cfg(windows)]
        if let Some(view) = &p.browser
            && let Err(e) = view.attach(w)
        {
            p.message = format!("Не удалось вернуть вкладку · {e}");
            return false;
        }
        p.find = None;
        #[cfg(unix)]
        if let Some(surface) = &p.visual.surface
            && !surface.transfer(w)
        {
            p.message = "WebKit · не удалось вернуть представление".into();
            return false;
        }
        p.host = None;
        p.window_placement = None;
        p.fullscreen.set(false);
        // A system close returns the controller without replacing a background
        // document. An explicit return also reveals the original tab if safe.
        if reveal
            && !self.web_obscured()
            && self.review.is_none()
            && self.move_progress.is_none()
            && !self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            if self.web.active != Some(i) {
                self.focus_web_tab(i, w, cx);
            }
            if self.web.active == Some(i) {
                w.activate_window();
                self.view_focus.focus(w, cx);
            }
        }
        if !self.displayed_pages().any(|page| page == i) {
            self.web.items[i].hide();
        }
        true
    }
}
impl Detached {
    fn return_page(&self, host: AnyWindowHandle, reveal: bool, cx: &mut Context<Self>) -> bool {
        self.owner
            .update(cx, |_, w, cx| {
                self.desk
                    .update(cx, |s, cx| {
                        let Some(i) = s.web.locate(&self.key) else {
                            return true;
                        };
                        s.reattach_web(i, host, reveal, w, cx)
                    })
                    .unwrap_or(true)
            })
            .unwrap_or(true)
    }
    fn tabs(&self, cmd: Cmd, w: &Window, cx: &mut Context<Self>) {
        let key = self.key.clone();
        let desk = self.desk.clone();
        let owner = self.owner;
        let host = w.window_handle();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, w, cx| {
                let _ = desk.update(cx, |s, cx| {
                    let Some(i) = s.web.locate(&key) else { return };
                    if s.web.items[i].host == Some(host) && !s.web.items[i].opening {
                        if matches!(cmd, Cmd::Quick) {
                            s.quick_from_window(w, cx);
                        } else {
                            s.show_window_tabs(cmd, host, w, cx);
                        }
                    }
                });
            });
        });
    }
    fn perform(&self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(op, Op::Fullscreen) {
            w.toggle_fullscreen();
            w.refresh();
            return;
        }
        if matches!(op, Op::Dock) {
            if self.return_page(w.window_handle(), true, cx) {
                w.remove_window();
            }
            return;
        }
        let key = self.key.clone();
        let desk = self.desk.clone();
        let owner = self.owner;
        let host = w.window_handle();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, w, cx| {
                let _ = desk.update(cx, |s, cx| {
                    let Some(i) = s.web.locate(&key) else { return };
                    if s.web.items[i].host == Some(host) {
                        s.page_op(i, op, w, cx)
                    }
                });
            });
        });
    }
    fn button(
        &self,
        id: usize,
        label: impl Into<SharedString>,
        op: Op,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(("web-op", id))
            .flex_none()
            .px_2()
            .py_1()
            .cursor_pointer()
            .hover(|d| d.bg(rgba(0x88888835)))
            .child(label.into())
            .on_click(cx.listener(move |s, _, w, cx| {
                s.perform(op, w, cx);
            }))
    }
}
impl Render for Detached {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = div().size_full();
        let Some(parent) = self.desk.upgrade() else {
            w.remove_window();
            return empty;
        };
        let s = parent.read(cx);
        let Some(i) = s.web.locate(&self.key) else {
            w.remove_window();
            return empty;
        };
        let lang = s.appearance.language;
        let p = &s.web.items[i];
        if p.opening {
            return empty;
        }
        if p.host != Some(w.window_handle()) {
            w.remove_window();
            return empty;
        }
        if w.is_window_active() {
            s.tab_visits.web(self.key.clone());
        }
        let video = p.video.is_some();
        let reading = p.reader_visible();
        let fullscreen = video && w.is_fullscreen();
        let free_f11 = video && s.shortcut_free("F11");
        p.fullscreen.set(fullscreen);
        let mut bar = div().flex().flex_none().items_center().p_1().bg(s.panel());
        if p.video.is_none() {
            bar = bar
                .when(p.can_move(Op::Back), |b| {
                    b.child(self.button(1, "←", Op::Back, cx))
                })
                .when(p.can_move(Op::Forward), |b| {
                    b.child(self.button(2, "→", Op::Forward, cx))
                })
                .child(self.button(3, "↻", Op::Reload, cx))
                .child(self.button(8, "↗", Op::External, cx))
                .when(p.can_find_page(), |b| {
                    b.child(self.button(12, lang.text("Найти", "Find"), Op::Find, cx))
                })
                .when(p.can_toggle_reader(), |b| {
                    b.child(self.button(
                        4,
                        if p.showing_reader() {
                            lang.text("Страница", "Page")
                        } else {
                            lang.text("Чтение", "Reader")
                        },
                        Op::Reader,
                        cx,
                    ))
                });
            if p.blocked > 0 {
                bar = bar.child(div().text_xs().child(format!(
                    "{} · {}",
                    lang.text("Блокировано", "Blocked"),
                    p.blocked
                )));
            }
            if reading {
                bar = bar
                    .when(s.can_save_reader(i, cx), |bar| {
                        bar.child(self.button(
                            5,
                            if p.selected().is_some() {
                                lang.text("Сохранить выделение", "Save selection")
                            } else {
                                lang.text("Сохранить копию", "Save copy")
                            },
                            Op::Save(p.reader_target()),
                            cx,
                        ))
                    })
                    .when(s.can_clip_reader(i, cx), |bar| {
                        bar.child(self.button(
                            13,
                            if p.selected().is_some() {
                                lang.text("Вырезка выделения…", "Clip selection…")
                            } else {
                                lang.text("Вырезка…", "Clip…")
                            },
                            Op::Clip(p.reader_target()),
                            cx,
                        ))
                    })
            }
        }
        let shortcut = hotkeys::Command::lookup(&Cmd::Close).and_then(|cmd| {
            cmd.keys(&s.workspace).into_iter().find(|key| {
                matches!(
                    hotkeys::resolve_window(&s.workspace, &s.layouts, key),
                    Some(Cmd::Close)
                )
            })
        });
        let label = shortcut.map_or_else(
            || lang.text("Вернуть вкладку", "Dock tab").to_string(),
            |key| {
                format!(
                    "{}  {}",
                    lang.text("Вернуть вкладку", "Dock tab"),
                    hotkeys::display_chord(key)
                )
            },
        );
        bar = bar
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(p.video.as_ref().unwrap_or(&p.url).clone()),
            )
            .children([false, true].map(|recent| {
                s.window_tab_button(recent)
                    .on_click(cx.listener(move |view, _, w, cx| {
                        view.tabs(
                            if recent {
                                Cmd::RecentTabs
                            } else {
                                Cmd::FindTabs
                            },
                            w,
                            cx,
                        );
                    }))
            }))
            .children(p.timestamp_button(self.desk.clone(), lang))
            .when(video, |b| {
                b.child(self.button(
                    7,
                    lang.text("На весь экран", "Full screen"),
                    Op::Fullscreen,
                    cx,
                ))
            })
            .child(self.button(
                8,
                if p.pinned {
                    lang.text("Открепить", "Unpin")
                } else {
                    lang.text("Закрепить", "Pin")
                },
                Op::Pin,
                cx,
            ))
            .child(self.button(6, label, Op::Dock, cx));
        let area = empty
            .flex()
            .flex_col()
            .bg(s.panel())
            .text_color(rgb(if s.appearance.light {
                0x272433
            } else {
                0xeeeaf9
            }))
            .when(!fullscreen, |d| d.child(bar));
        div().size_full().child(
            p.content(
                area,
                i,
                false,
                &s.workspace.web_folder,
                self.desk.clone(),
                s.accent(),
                self.focus.clone(),
                s.appearance.language,
            )
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(move |s, event: &KeyDownEvent, w, cx| {
                if !video
                    && s.desk
                        .update(cx, |d, cx| {
                            let Some(i) = d.web.locate(&s.key) else {
                                return false;
                            };
                            d.web_find_key(i, event, s.focus.is_focused(w), w, cx)
                        })
                        .unwrap_or(false)
                {
                    return;
                }
                if !video
                    && s.focus.is_focused(w)
                    && s.desk
                        .update(cx, |d, cx| {
                            let Some(i) = d.web.locate(&s.key) else {
                                return false;
                            };
                            let page = &mut d.web.items[i];
                            page.host == Some(w.window_handle()) && page.reader_key(event, cx)
                        })
                        .unwrap_or(false)
                {
                    cx.stop_propagation();
                    w.prevent_default();
                    return;
                }
                if video
                    && event.keystroke.modifiers == Modifiers::default()
                    && ((event.keystroke.key == "escape" && w.is_fullscreen())
                        || (free_f11 && event.keystroke.key == "f11"))
                {
                    cx.stop_propagation();
                    w.prevent_default();
                    if !event.is_held {
                        s.perform(Op::Fullscreen, w, cx);
                    }
                    return;
                }
                let Some(key) = hotkeys::chord(&event.keystroke) else {
                    return;
                };
                let Ok(Some(cmd)) = s.desk.read_with(cx, |d, _| {
                    hotkeys::resolve_window(&d.workspace, &d.layouts, &key)
                }) else {
                    return;
                };
                let op = match cmd {
                    Cmd::Quick | Cmd::FindTabs | Cmd::RecentTabs => None,
                    Cmd::CloseWindow => {
                        w.prevent_default();
                        cx.stop_propagation();
                        if !event.is_held && s.return_page(w.window_handle(), false, cx) {
                            w.remove_window();
                        }
                        return;
                    }
                    Cmd::Close => Some(Op::Dock),
                    _ => {
                        let Some(op) = page_shortcut(&cmd) else {
                            return;
                        };
                        Some(op)
                    }
                };
                w.prevent_default();
                cx.stop_propagation();
                if !event.is_held {
                    if let Some(op) = op {
                        s.perform(op, w, cx);
                    } else {
                        s.tabs(cmd, w, cx);
                    }
                }
            })),
        )
    }
}
