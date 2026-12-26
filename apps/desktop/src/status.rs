use super::*;
use ropey::LineType;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Reading,
    Live,
    Source,
}
impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Reading => "Чтение",
            Self::Live => "Live Preview",
            Self::Source => "Исходник",
        }
    }
}

impl Desk {
    fn status_mode(&self) -> Mode {
        if self.preview() {
            Mode::Reading
        } else if self.workspace.live {
            Mode::Live
        } else {
            Mode::Source
        }
    }

    fn set_status_mode(
        &mut self,
        id: EntityId,
        mode: Mode,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.special_view()
            || self.graph.is_some()
            || self.move_progress.is_some()
            || self.review.is_some()
            || self.picker.is_some()
            || !self.tabs.get(self.active).is_some_and(|t| {
                t.e.entity_id() == id && t.popout.is_none() && !t.e.read(cx).is_composing()
            })
        {
            return;
        }
        if (mode == Mode::Reading) != self.preview() {
            self.action(Cmd::Read, w, cx);
        }
        if mode != Mode::Reading
            && !self.preview()
            && self
                .tabs
                .get(self.active)
                .is_some_and(|t| t.e.entity_id() == id)
            && self.workspace.live != (mode == Mode::Live)
            && let Err(error) = self.change_setting(settings::Setting::Live, w, cx)
        {
            self.status = error;
            cx.notify();
        }
    }

    pub(super) fn note_status(&self, t: &Tab, w: &Window, cx: &Context<Self>) -> Div {
        let width = w.viewport_size().width;
        let linked = self.selected_link(false);
        let mirror = linked.and_then(|l| l.editor());
        let editor = mirror.as_ref().unwrap_or(&t.e).read(cx);
        let id = t.e.entity_id();
        let hover = self.chrome_hover();
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .text_sm()
            .whitespace_nowrap();
        if t.popout.is_some() && linked.is_none() {
            return row.child("В отдельном окне");
        }
        if t.conflict.is_some() {
            row = row.child(
                div()
                    .text_color(rgb(if self.appearance.light {
                        0xab3026
                    } else {
                        0xff9689
                    }))
                    .child("Конфликт"),
            );
        } else if self
            .pending_save
            .as_ref()
            .is_some_and(|job| job.contains(id))
        {
            row = row.child("Сохранение…");
        } else if t.draft.is_some() {
            row = row.child("Черновик");
        }
        if width >= px(900.) && (mirror.is_some() || (linked.is_none() && !self.preview())) {
            let text = editor.text();
            let at = editor.cursor();
            let line = text.byte_to_line_idx(at, LineType::LF);
            let start = text.line_to_byte_idx(line, LineType::LF);
            let column = text.byte_to_utf16_idx(at) - text.byte_to_utf16_idx(start);
            row = row.child(
                div()
                    .id("status-cursor")
                    .px_2()
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Строка и столбец в UTF-16")
                            .build(w, cx)
                    })
                    .child(format!("Стр. {} · Стлб. {}", line + 1, column + 1)),
            );
        }
        if width >= px(760.) {
            for (key, icon, title, command) in [
                (
                    "status-backlinks",
                    Icon::Incoming,
                    "Обратные ссылки",
                    Cmd::Backlinks,
                ),
                (
                    "status-outgoing",
                    Icon::Outgoing,
                    "Исходящие ссылки",
                    Cmd::Outgoing,
                ),
            ] {
                if self.enabled(&command) {
                    let outgoing = matches!(command, Cmd::Outgoing);
                    row = row.child(
                        div()
                            .id(key)
                            .role(Role::Button)
                            .aria_label(title)
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover))
                            .child(self.glyph(icon, 15.))
                            .when(outgoing, |d| d.child(t.n.links.len().to_string()))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(if outgoing {
                                    "Исходящие ссылки в сохранённой заметке"
                                } else {
                                    title
                                })
                                .build(w, cx)
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.visible_note().is_some_and(|t| t.e.entity_id() == id) {
                                    s.action(command.clone(), w, cx);
                                }
                            })),
                    );
                }
            }
        }
        if width >= px(610.) && self.workspace.words {
            row = if linked.is_some() {
                row.child(self.linked_counts())
            } else {
                row.child(t.status_counts())
            };
        }
        if let Some(link) = linked {
            let expected = std::rc::Rc::downgrade(link);
            return row.child(
                div()
                    .id("status-linked")
                    .px_2()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .child("Связанный вид")
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Редактировать здесь").build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.selected_link(false)
                            .is_some_and(|l| expected.ptr_eq(&std::rc::Rc::downgrade(l)))
                        {
                            s.action(Cmd::Read, w, cx);
                        }
                    })),
            );
        }
        let current = self.status_mode();
        let next = if current != Mode::Reading {
            Mode::Reading
        } else if self.workspace.live {
            Mode::Live
        } else {
            Mode::Source
        };
        let desk = cx.weak_entity();
        row.child(
            div()
                .id("status-mode")
                .role(Role::Button)
                .aria_label(current.label())
                .flex()
                .gap_1()
                .items_center()
                .px_2()
                .rounded_sm()
                .cursor_pointer()
                .hover(move |d| d.bg(hover))
                .child(self.glyph(
                    if current == Mode::Reading {
                        Icon::Read
                    } else {
                        Icon::New
                    },
                    14.,
                ))
                .child(current.label())
                .tooltip(|w, cx| {
                    gpui_component::tooltip::Tooltip::new(
                        "Чтение или правка · Правая кнопка — выбор режима",
                    )
                    .build(w, cx)
                })
                .on_click(cx.listener(move |s, _, w, cx| s.set_status_mode(id, next, w, cx)))
                .context_menu(move |mut menu, _, _| {
                    for mode in [Mode::Reading, Mode::Live, Mode::Source] {
                        let desk = desk.clone();
                        menu = menu.item(
                            PopupMenuItem::new(mode.label())
                                .checked(mode == current)
                                .on_click(move |_, w, cx| {
                                    let _ =
                                        desk.update(cx, |s, cx| s.set_status_mode(id, mode, w, cx));
                                }),
                        );
                    }
                    menu
                }),
        )
    }
}
