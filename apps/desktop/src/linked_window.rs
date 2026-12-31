use super::*;
use linked_backlinks::Linked;

impl Desk {
    pub(super) fn linked_window(&self, l: &Linked) -> Option<WindowId> {
        let id = l.anchor?;
        self.tabs
            .iter()
            .find(|t| t.e.entity_id() == id)?
            .popout
            .map(|h| h.window_id())
    }

    // Navigation and file changes belong to the original workspace. Defer
    // until the popout's event handler has released the Desk entity.
    pub(super) fn linked_route(
        &self,
        host: AnyWindowHandle,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) {
        let epoch = self.window_epoch.clone();
        let desk = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = host.update(cx, |_, w, cx| {
                let _ = desk.update(cx, |s, cx| {
                    if Arc::ptr_eq(&epoch, &s.window_epoch)
                        && s.workspace.backlinks
                        && s.move_progress.is_none()
                    {
                        run(s, w, cx);
                    }
                });
            });
        });
    }

    pub(super) fn linked_button(
        &self,
        host: Option<AnyWindowHandle>,
        id: usize,
        label: String,
        cmd: Cmd,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(host) = host else {
            return self.btn(id, label, cmd, cx).into_any_element();
        };
        let hover = self.selected();
        div()
            .id(id)
            .px_2()
            .py_1()
            .min_w_0()
            .cursor_pointer()
            .rounded_md()
            .hover(move |d| d.bg(hover))
            .child(div().truncate().child(label))
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                let cmd = cmd.clone();
                if let Cmd::DocumentMention(panel, op) = cmd {
                    if !s.workspace.backlinks || s.move_progress.is_some() {
                        return;
                    }
                    if matches!(
                        op,
                        backlinks::Op::Link(..)
                            | backlinks::Op::SaveReview(..)
                            | backlinks::Op::Card(..)
                    ) {
                        s.linked_route(host, cx, move |s, w, cx| {
                            if s.rename.is_none()
                                && s.picker.is_none()
                                && s.deleting.is_none()
                                && !s.jump_busy(cx)
                            {
                                s.mention_op(Some(panel), op, w, cx);
                            }
                        });
                    } else {
                        s.mention_op(Some(panel), op, w, cx);
                    }
                    return;
                }
                s.linked_route(host, cx, move |s, w, cx| {
                    let activate = matches!(cmd, Cmd::Open(_) | Cmd::DockLinked(..));
                    s.action(cmd, w, cx);
                    if activate {
                        w.activate_window();
                    }
                });
            }))
            .into_any_element()
    }

    pub(super) fn window_links(
        &self,
        h: AnyWindowHandle,
        host: AnyWindowHandle,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.appearance.language;
        let belongs = |l: &&Linked| self.linked_window(l) == Some(h.window_id());
        let selected = self.linked_backlinks.iter().rev().find(belongs)?;
        let mut strip = div()
            .flex()
            .flex_wrap()
            .items_center()
            .text_xs()
            .child(
                div()
                    .text_color(self.accent())
                    .child(lang.text("Обратные ссылки", "Backlinks")),
            )
            .child(self.linked_button(
                Some(host),
                199000,
                lang.text("В главное окно", "Move to main window").into(),
                Cmd::DockLinked(selected.note, None),
                cx,
            ));
        let mut destinations = div()
            .id(("linked-destinations", selected.id()))
            .w_full()
            .flex()
            .gap_1()
            .overflow_x_scroll();
        let mut count = 0;
        if self.web.active.is_none() {
            for (position, slot) in self.linked_group_order().into_iter().enumerate() {
                destinations = destinations.child(div().flex_none().child(self.linked_button(
                    Some(host),
                    298000 + count,
                    format!("{} {}", lang.text("Группа", "Group"), position + 1),
                    Cmd::DockLinked(selected.note, Some(slot)),
                    cx,
                )));
                count += 1;
            }
        }
        for &other in &self.popouts {
            if other != h
                && let Some(tab) = self.window_tab(other)
            {
                destinations = destinations.child(div().flex_none().max_w(px(280.)).child(
                    self.linked_button(
                        Some(host),
                        298000 + count,
                        format!("{} · {}", lang.text("В окно", "Move to window"), tab.n.path),
                        Cmd::WindowLinked(selected.note, tab.e.entity_id()),
                        cx,
                    ),
                ));
                count += 1;
            }
        }
        if count > 0 {
            strip = strip.child(destinations);
        }
        for (i, t) in self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .enumerate()
        {
            let id = t.e.entity_id();
            if !self
                .linked_backlinks
                .iter()
                .filter(belongs)
                .any(|l| l.note == id)
            {
                continue;
            }
            strip = strip.child(
                div()
                    .flex()
                    .min_w_0()
                    .max_w_full()
                    .items_center()
                    .when(id == selected.note, |d| d.bg(self.selected()))
                    .child(self.linked_button(
                        Some(host),
                        199001 + 2 * i,
                        t.n.path.clone(),
                        Cmd::SelectLinked(id),
                        cx,
                    ))
                    .child(self.linked_button(
                        Some(host),
                        199002 + 2 * i,
                        "×".into(),
                        Cmd::CloseLinked(id),
                        cx,
                    )),
            );
        }
        Some(
            div()
                .id(("window-links", selected.id()))
                .flex_none()
                .relative()
                .flex()
                .flex_col()
                .min_h_0()
                .h(relative(
                    selected.sizes.window_height.unwrap_or(390) as f32 / 1000.,
                ))
                .overflow_hidden()
                .border_t_1()
                .border_color(self.selected())
                .px_3()
                .py_1()
                .child(
                    div()
                        .id(("linked-window-scroll", selected.id()))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&selected.panel.scroll)
                        .child(strip)
                        .child(self.mentions_at(
                            Some(selected.id()),
                            &selected.panel,
                            Some(host),
                            cx,
                        )),
                )
                .child(self.linked_divider(
                    selected,
                    linked_backlinks::Dock::Window(h.window_id()),
                    cx,
                ))
                .into_any_element(),
        )
    }
}
