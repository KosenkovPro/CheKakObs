use super::*;

impl Popout {
    pub(super) fn title_row(
        &self,
        desk: &Desk,
        path: &note_path::NotePath,
        note_width: gpui::Length,
        id: EntityId,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let Some((_, _, field)) = desk
            .rename
            .as_ref()
            .and_then(|r| r.window_title())
            .filter(|(child, editor, _)| *child == w.window_handle() && *editor == id)
        else {
            return path.title(desk, None, note_width);
        };
        let lang = desk.appearance.language;
        let key = field.entity_id();
        let style = desk
            .appearance
            .theme_colors
            .tasks(desk.appearance.light)
            .inline_title(desk.appearance.note_font());
        let button = |name: &'static str, icon, label: &'static str, accept| {
            desk.link_tool(name, icon, label, label.into())
                .on_click(cx.listener(move |p, _, w, cx| {
                    cx.stop_propagation();
                    p.finish_title(key, accept, w, cx);
                }))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .min_w_0()
            .gap_1()
            .px_1()
            .pt_1()
            .pb_2()
            .when_some(style.margin_bottom_px, |d, margin| d.pb(px(margin)))
            .when(desk.workspace.readable, |d| {
                d.max_w(note_width)
            })
            .child(
                div().min_w_0().flex_1().child(
                    Input::new(field).aria_label(lang.text("Название заметки", "Note title")),
                ),
            )
            .child(button(
                "title-confirm",
                Icon::Confirm,
                lang.text("Продолжить", "Continue"),
                true,
            ))
            .child(button(
                "title-cancel",
                Icon::Close,
                lang.text("Отменить", "Cancel"),
                false,
            ))
    }

    pub(super) fn title_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(parent) = self.desk.upgrade() else {
            return false;
        };
        let Some((child, id, field)) = parent
            .read(cx)
            .rename
            .as_ref()
            .and_then(|r| r.window_title())
        else {
            return false;
        };
        if child != w.window_handle()
            || self.id != Some(id)
            || !field.read(cx).focus_handle(cx).is_focused(w)
        {
            return false;
        }
        let field = field.clone();
        if crate::field_history::field_history_key(&field, e, w, cx) {
            cx.notify();
            return true;
        }
        // Let the input handle ordinary text, editing chords and IME preedit.
        if !field.read(cx).is_composing() && matches!(e.keystroke.key.as_str(), "enter" | "escape")
        {
            let key = field.entity_id();
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                self.finish_title(key, e.keystroke.key == "enter", w, cx);
            }
        }
        true
    }

    fn finish_title(
        &mut self,
        key: EntityId,
        accept: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let child = w.window_handle();
        let Some(id) = self.id else { return };
        let desk = self.desk.clone();
        let _ = self.owner.update(cx, |_, owner, cx| {
            let _ = desk.update(cx, |d, cx| {
                let Some((host, editor, field)) = d.rename.as_ref().and_then(|r| r.window_title())
                else {
                    return;
                };
                if host != child
                    || editor != id
                    || field.entity_id() != key
                    || field.read(cx).is_composing()
                    || !d
                        .selected_window_note(child)
                        .is_some_and(|(t, visit)| t.e.entity_id() == id && visit.is_none())
                {
                    return;
                }
                if accept {
                    d.plan_move(owner, cx);
                } else {
                    d.rename = None;
                    d.status = d
                        .appearance
                        .language
                        .text("Переименование отменено", "Rename cancelled")
                        .into();
                }
                cx.notify();
            });
        });
        if self
            .desk
            .read_with(cx, |d, _| {
                d.rename.as_ref().and_then(|r| r.window_title()).is_none()
            })
            .unwrap_or(false)
        {
            if let Some(reader) = self.readers.get(&id) {
                reader.focus_page(w, cx);
            } else if let Ok(Some(editor)) = self
                .desk
                .read_with(cx, |d, _| d.link_source(id).map(|t| t.e.clone()))
            {
                editor.update(cx, |e, cx| e.focus(w, cx));
            }
        }
        cx.notify();
    }
}
