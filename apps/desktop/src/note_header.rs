use super::*;
use groups::Pane;

impl Desk {
    pub(super) fn toggle_reader(
        &mut self,
        target: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use reading::find::Transfer;
        if !self.guard_pane_base(target, cx) {
            return;
        }
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
            || !target.pane(self).is_some_and(|p| {
                !p.mirror.read(cx).is_composing()
                    && !p.reader_find.as_ref().is_some_and(|f| f.composing(cx))
                    && !p.state.selected.is_empty()
                    && p.file.is_none()
                    && !p.state.empty_tabs.contains(&true)
            })
            || !self.sync(w, cx)
        {
            return;
        }
        if let Some(p) = target.pane_mut(self) {
            p.state.reading = !p.state.reading;
            let editor = p.mirror.clone();
            let entering = p.state.reading;
            if entering {
                let scroll = p.scroll.clone();
                let focus = p.selection_focus.clone();
                self.enter_reading_search(&editor, scroll, focus, self.appearance.language, w, cx);
            } else {
                self.selection_to_editor(target, &editor, cx);
                self.leave_reading_search(&editor, cx);
            }
            self.reload_reader(target, cx);
            if entering {
                self.selection_to_reader(target, &editor, cx);
            }
            self.focus_document(w, cx);
        }
    }

    pub(super) fn note_actions(
        &self,
        target: PaneTarget,
        reading: bool,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_none()
            .when(self.workspace.properties, |row| {
                row.child(self.pane_tool(
                    target,
                    187022,
                    Icon::PropertyList,
                    Cmd::NoteProperties,
                    cx,
                ))
            })
            .when(reading, |row| {
                row.child(self.pane_tool(target, 187021, Icon::Refresh, Cmd::RefreshReading, cx))
            })
            .child(self.pane_tool(
                target,
                2,
                if reading { Icon::New } else { Icon::Read },
                if target == PaneTarget::Active {
                    Cmd::Read
                } else {
                    Cmd::OtherRead
                },
                cx,
            ))
            .child(self.pane_tool(target, 15, Icon::More, Cmd::Menu, cx))
    }

    pub(super) fn note_header(
        &self,
        target: PaneTarget,
        path: &str,
        reading: bool,
        cx: &Context<Self>,
    ) -> Div {
        let breadcrumb = note_path::NotePath::group(self, target, path, cx);
        div()
            .flex()
            .w_full()
            .items_center()
            .flex_none()
            .h(px(36.))
            .mb_2()
            .child(self.pane_tool(target, 12, Icon::Back, Cmd::GoBack, cx))
            .child(self.pane_tool(target, 13, Icon::Forward, Cmd::GoForward, cx))
            .child(breadcrumb.trail())
            .child(self.note_actions(target, reading, cx))
    }

    pub(super) fn inactive_note(&self, p: &Pane, target: PaneTarget, cx: &Context<Self>) -> Div {
        let font = crate::fonts::note(self.appearance.mono);
        let size = px(self.appearance.font as f32);
        let id = p.mirror.entity_id();
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .px_3()
            .pb_4()
            .pt_1()
            .flex()
            .flex_col()
            .items_center()
            .when(self.workspace.header, |d| {
                d.child(self.note_header(target, &p.state.selected, p.state.reading, cx))
            })
            .when(self.workspace.show_title(), |d| {
                let path = note_path::NotePath::group(self, target, &p.state.selected, cx);
                d.child(path.title(self, Some(cx)))
            })
            .child(
                div()
                    .id(("mirror-editor", id))
                    .when(self.appearance.font_wheel, |d| {
                        d.relative()
                            .child(crate::font_wheel::capture(cx.weak_entity(), None))
                    })
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .font_family(font)
                    .text_size(size)
                    .when_some(self.appearance.note_line_height(), |d, h| {
                        d.line_height(relative(h))
                    })
                    .when(self.workspace.readable, |d| {
                        d.max_w(px(self.workspace.readable_width() as f32))
                    })
                    .when(p.state.reading, |d| d.child(self.reading_view(target, cx)))
                    .when(!p.state.reading, |d| {
                        // Keep property controls outside the editor's mouse-up
                        // handler so a click cannot switch groups before dispatch.
                        let body = self
                            .card_events(div().id(("pane-body", id)).size_full(), id, cx)
                            .on_mouse_move(
                                cx.listener(move |s, e, _, cx| s.hover_editor(id, e, cx)),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, ev, _, cx| s.press_mirror(id, ev, cx)),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |s, ev, w, cx| s.release_mirror(id, ev, w, cx)),
                            )
                            .on_action(cx.listener(
                                move |s, action: &editor_menu::PaneCommand, w, cx| {
                                    s.run_pane_menu(target, action, w, cx);
                                },
                            ))
                            .on_action(cx.listener(
                                move |s, action: &popout::linked::Correction, w, cx| {
                                    s.correct_pane_word(target, action, w, cx);
                                },
                            ))
                            .child(
                                Editor::new(&p.mirror)
                                    .context_menu(editor_menu::pane_menu(
                                        cx.weak_entity(),
                                        target,
                                        id,
                                    ))
                                    .size_full()
                                    .readonly(true)
                                    .appearance(false)
                                    .bordered(false)
                                    .font_family(font)
                                    .text_size(size)
                                    .when_some(self.appearance.note_line_height(), |d, h| {
                                        d.line_height(relative(h))
                                    })
                                    .aria_label(if target == PaneTarget::Secondary {
                                        "Соседняя группа"
                                    } else {
                                        "Группа вкладок"
                                    }),
                            );
                        d.relative()
                            .child(body)
                            .children(self.split_property_layer(target, cx))
                    }),
            )
    }
}
