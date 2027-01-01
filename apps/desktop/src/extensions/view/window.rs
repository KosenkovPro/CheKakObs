use super::*;

struct Floating {
    desk: WeakEntity<Desk>,
    instance: Arc<u64>,
}

#[derive(Default)]
pub(super) struct Hosting {
    pub opening: bool,
    ticket: Arc<()>,
    pub window: Option<AnyWindowHandle>,
    pub owner: Option<AnyWindowHandle>,
}

impl View {
    pub(crate) fn docked(&self) -> bool {
        self.hosting.window.is_none()
    }
    fn attached_to(&self, h: AnyWindowHandle) -> bool {
        self.hosting
            .window
            .is_some_and(|win| win.window_id() == h.window_id())
    }
}

impl Render for Floating {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let handle = w.window_handle();
        self.desk
            .update(cx, |d, cx| {
                let Some(view) = d
                    .package_view
                    .as_ref()
                    .filter(|v| Arc::ptr_eq(&v.instance, &self.instance) && v.attached_to(handle))
                else {
                    return div();
                };
                d.package_view_panel(view, w, cx)
            })
            .unwrap_or_else(|_| div())
    }
}

impl Desk {
    pub(super) fn dock_package_view(&mut self, cx: &mut Context<Self>) -> Result<(), &'static str> {
        let view = self.package_view.as_mut().ok_or("Panel closed")?;
        if view.docked() {
            return Err("Panel already docked");
        }
        view.hosting = Hosting::default();
        cx.notify();
        Ok(())
    }

    pub(super) fn float_package_view(
        &mut self,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let view = self.package_view.as_ref().ok_or("Panel closed")?;
        if !view.docked() || view.hosting.opening {
            return Err("Panel already detached or opening");
        }
        let (_, command, _) = view.resolve(self).ok_or("Package changed")?;
        let (display_id, bounds) = crate::placement::restore(
            None,
            crate::placement::parent_display(w, cx),
            [520., 420.],
            cx,
        )
        .ok_or("No eligible display")?;
        let area = bounds.get_bounds().size;
        let options = WindowOptions {
            app_id: Some(crate::APP_ID.into()),
            window_bounds: Some(bounds),
            display_id,
            window_min_size: Some(size(area.width.min(px(380.)), area.height.min(px(200.)))),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("{} — CheKakObs", command.name).into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let owner = w.window_handle();
        let desk = cx.weak_entity();
        let instance = view.instance.clone();
        let opening = instance.clone();
        let hosting = &mut self.package_view.as_mut().unwrap().hosting;
        hosting.opening = true;
        hosting.ticket = Arc::new(());
        let ticket = hosting.ticket.clone();
        let lease = ticket.clone();
        cx.notify();
        let opening_guard = std::rc::Rc::downgrade(&self.window_openings);
        let cli_focus = self.cli_focus.clone();
        let pending = cx.open_window(options, move |win, cx| {
            let handle = win.window_handle();
            let panel = cx.new(|cx| {
                cli_focus.track(win, cx);
                if let Some(parent) = desk.upgrade() {
                    cx.observe(&parent, move |panel: &mut Floating, parent, cx| {
                        let d = parent.read(cx);
                        if d.package_view.as_ref().is_some_and(|v| {
                            Arc::ptr_eq(&v.instance, &panel.instance)
                                && (v.hosting.opening || v.attached_to(handle))
                                && v.resolve(d).is_some()
                        }) {
                            cx.notify();
                        } else {
                            cx.defer(move |cx| {
                                let _ = handle.update(cx, |_, w, _| w.remove_window());
                            });
                        }
                    })
                    .detach();
                    cx.observe_release(&parent, move |_, _, cx| {
                        cx.defer(move |cx| {
                            let _ = handle.update(cx, |_, w, _| w.remove_window());
                        });
                    })
                    .detach();
                }
                cx.on_release(move |panel: &mut Floating, cx| {
                    let stamp = panel.instance.clone();
                    let weak = panel.desk.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |d, cx| {
                            if let Some(view) = &mut d.package_view
                                && Arc::ptr_eq(&view.instance, &stamp)
                                && Arc::ptr_eq(&view.hosting.ticket, &ticket)
                                && (view.attached_to(handle)
                                    || (view.hosting.opening && view.docked()))
                            {
                                view.hosting = Hosting::default();
                                cx.notify();
                            }
                        });
                    });
                })
                .detach();
                Floating { desk, instance }
            });
            cx.new(|cx| Root::new(panel, win, cx))
        });
        cx.spawn(async move |desk, cx| {
            let _opening_guard = opening_guard;
            let result = pending.await;
            let mut keep = false;
            let _ = desk.update(cx, |d, cx| {
                if !d.same_package_view(&opening) {
                    return;
                }
                let view = d.package_view.as_mut().unwrap();
                if !view.hosting.opening || !Arc::ptr_eq(&view.hosting.ticket, &lease) {
                    return;
                }
                view.hosting.opening = false;
                if let Ok(handle) = &result {
                    view.hosting.window = Some((*handle).into());
                    view.hosting.owner = Some(owner);
                    keep = true;
                } else {
                    d.status = d
                        .appearance
                        .language
                        .text(
                            "Не удалось открыть панель в новом окне",
                            "Could not open the panel window",
                        )
                        .into();
                }
                cx.notify();
            });
            if !keep && let Ok(handle) = result {
                let _ = handle.update(cx, |_, w, _| w.remove_window());
            }
        })
        .detach();
        Ok(())
    }

    pub(super) fn package_button(
        &mut self,
        instance: &Arc<u64>,
        cmd: &Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.same_package_view(instance) || self.mcp_dialog_open() || !self.enabled(cmd) {
            return;
        }
        let Some(view) = &self.package_view else {
            return;
        };
        let Some(main) = view.hosting.owner else {
            self.action(cmd.clone(), w, cx);
            return;
        };
        if !view.attached_to(w.window_handle()) {
            return;
        }
        // Finish the panel callback before borrowing the main window.
        let desk = cx.weak_entity();
        let source = w.window_handle();
        let stamp = instance.clone();
        let cmd = cmd.clone();
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if d.same_package_view(&stamp)
                        && d.package_view
                            .as_ref()
                            .is_some_and(|v| v.attached_to(source))
                        && !d.mcp_dialog_open()
                        && d.enabled(&cmd)
                    {
                        main.activate_window();
                        d.action(cmd, main, cx);
                    }
                });
            });
        });
    }
}
