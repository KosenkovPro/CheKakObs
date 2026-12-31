use super::*;
use crate::picker::Mode;

impl Desk {
    pub(crate) fn show_property_list(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&Cmd::NoteProperties) || self.picker.is_some() || self.jump_busy(cx) {
            return;
        }
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        let source = Snapshot::capture(t, cx);
        self.install_list(source, w, cx);
    }

    pub(super) fn install_list(
        &mut self,
        source: Rc<Snapshot>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        self.start_picker(
            Mode::PropertyList(Box::new(Sheet {
                serial: next_identity(),
                source,
                focus: focus.clone(),
                cursor: None,
                scroll: ScrollHandle::default(),
                edit: None,
                error: None,
            })),
            w,
            cx,
        );
        if matches!(
            self.picker.as_ref().map(|p| &p.mode),
            Some(Mode::PropertyList(_))
        ) {
            focus.focus(w, cx);
        }
    }

    fn apply_list_choice(
        &mut self,
        src: Rc<Snapshot>,
        pick: Pick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(message) = self.choose_list_field(src, pick, w, cx) {
            if let Some(p) = self.picker.as_mut() {
                p.error = message;
            } else {
                self.status = message;
            }
            cx.notify();
        }
    }

    pub(super) fn choose_list_field(
        &mut self,
        src: Rc<Snapshot>,
        pick: Pick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !matches!(self.picker.as_ref().map(|p|&p.mode),Some(Mode::PropertyList(sheet)) if Rc::ptr_eq(&sheet.source,&src))
            || !self.enabled(&Cmd::NoteProperties)
            || self.jump_busy(cx)
        {
            return Err("Список свойств недоступен".into());
        }
        let t = self
            .tabs
            .get(self.active)
            .filter(|t| src.reading == t.reading && src.current(t, cx))
            .ok_or("Заметка изменилась. Откройте список заново")?;
        let revision = t.n.rev.clone();
        let editor = t.e.clone();
        match pick {
            Pick::List => return Err("Список уже открыт".into()),
            Pick::SearchProperty(query) => {
                if !self.workspace.search_enabled
                    || t.conflict.is_some()
                    || self.q.read(cx).is_composing()
                {
                    return Err("Поиск по свойству недоступен".into());
                }
                self.dismiss_picker(w, cx);
                self.search_property_query(query, w, cx);
            }
            Pick::SearchTag(name, toggle) => {
                if !self.workspace.search_enabled
                    || t.conflict.is_some()
                    || self.q.read(cx).is_composing()
                {
                    return Err("Поиск по тегу недоступен".into());
                }
                self.dismiss_picker(w, cx);
                self.action(Cmd::SearchTag(name, toggle), w, cx);
            }
            Pick::Web(url) => {
                if !self.workspace.web
                    || t.opening
                    || t.conflict.is_some()
                    || t.e.read(cx).is_composing()
                {
                    return Err(self
                        .appearance
                        .language
                        .text("Веб-страница недоступна", "Web page unavailable")
                        .into());
                }
                self.dismiss_picker(w, cx);
                self.action(Cmd::Link(src.path.clone(), url), w, cx);
            }
            Pick::Follow(link, modifiers) => {
                if t.conflict.is_some()
                    || !self
                        .v
                        .journal_link_current(&self.workspace.journal, &src.path, &link)
                {
                    return Err("Цель ссылки изменилась".into());
                }
                self.dismiss_picker(w, cx);
                self.action(Cmd::property_link(src.path.clone(), link, modifiers), w, cx);
            }
            Pick::Source => {
                self.dismiss_picker(w, cx);
                if src.reading {
                    self.tabs[self.active].reading = false;
                    self.tabs[self.active].outline.clear_restore();
                    self.reload_page(cx);
                }
                editor.update(cx, |e, cx| {
                    e.set_folded(0, false, cx);
                    e.set_cursor_position(gpui_component::input::Position::new(0, 0), w, cx);
                    e.focus(w, cx);
                });
            }
            Pick::Edit(_, Op::Add(_)) => {
                self.add_property(false, w, cx)?;
                if !matches!(
                    self.picker.as_ref().map(|p| &p.mode),
                    Some(Mode::Property(_))
                ) {
                    return Err(self.status.clone());
                }
            }
            Pick::Edit(key, op) => {
                let edit = if let Op::RemoveItem(i) = op {
                    Op::Value(i)
                } else {
                    op
                };
                self.open_property(key, edit, src.path.clone(), revision, w, cx)?;
                if matches!(op, Op::RemoveItem(_)) {
                    self.delete_property(w, cx);
                }
            }
        }
        cx.notify();
        Ok(())
    }

    pub(crate) fn property_list_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(Mode::PropertyList(sheet)) = self.picker.as_mut().map(|p| &mut p.mode) else {
            return false;
        };
        let key = e.keystroke.key.as_str();
        if let Some(pick) = sheet.reorder_key(e) {
            let src = sheet.source.clone();
            self.apply_list_choice(src, pick, w, cx);
        } else if key == "escape" {
            self.dismiss_picker(w, cx);
        } else if key == "enter"
            && !e.is_held
            && (e.keystroke.modifiers.control || e.keystroke.modifiers.platform)
        {
            if let Some(pick) = sheet.selected_link(&self.v, &self.workspace, e.keystroke.modifiers)
            {
                let src = sheet.source.clone();
                self.apply_list_choice(src, pick, w, cx);
            }
        } else if !e.keystroke.modifiers.modified() {
            match key {
                "up" | "down" | "left" | "right" | "home" | "end" => {
                    sheet.move_cursor(key);
                    cx.notify();
                }
                "enter" if !e.is_held => {
                    if let Some(pick) = sheet.selected_pick(&self.workspace) {
                        let src = sheet.source.clone();
                        self.apply_list_choice(src, pick, w, cx);
                    }
                }
                _ => (),
            }
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }

    pub(crate) fn property_list_view(&self, sheet: &Sheet, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let close = lang.text("Закрыть", "Close");
        let body = Popout::render_fields(
            Self::apply_list_choice,
            sheet.source.clone(),
            self,
            sheet.cursor,
            cx,
        );
        let error = self
            .picker
            .as_ref()
            .map(|p| p.error.clone())
            .unwrap_or_default();
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt_8()
            .pb_4()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(rgba(0x00000066))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            s.dismiss_picker(w, cx)
                        }),
                    ),
            )
            .child(
                div()
                    .id("main-property-list")
                    .occlude()
                    .track_focus(&sheet.focus)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .bg(self.panel())
                    .shadow_lg()
                    .rounded_lg()
                    .w(px(560.))
                    .max_w(relative(0.93))
                    .max_h_full()
                    .p_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_none()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(self.accent())
                                    .child(format!(
                                        "{} · {}",
                                        lang.text("СВОЙСТВА", "PROPERTIES"),
                                        sheet.source.path
                                    )),
                            )
                            .child(
                                self.link_tool(
                                    "close-field-list",
                                    Icon::Close,
                                    close,
                                    close.into(),
                                )
                                .on_click(cx.listener(|s, _, w, cx| s.dismiss_picker(w, cx))),
                            ),
                    )
                    .child(
                        body.id("main-list-body")
                            .min_h_0()
                            .track_scroll(&sheet.scroll)
                            .overflow_y_scroll(),
                    )
                    .when(!error.is_empty(), |d| d.child(div().text_sm().child(error)))
                    .child(sheet.navigation_hint(self)),
            )
    }
}
