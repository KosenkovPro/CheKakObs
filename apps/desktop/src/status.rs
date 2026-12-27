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
            let (line, column) = cursor_position(editor);
            row = row.child(
                div()
                    .id("status-cursor")
                    .role(Role::Button)
                    .aria_label(format!("Перейти к строке · {line}, столбец {column}"))
                    .cursor_pointer()
                    .rounded_sm()
                    .hover(move |d| d.bg(hover))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.visible_note().is_some_and(|t| t.e.entity_id() == id) {
                            s.start_line_jump(w, cx);
                        }
                    }))
                    .px_2()
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Перейти к строке · Столбец в UTF-16")
                            .build(w, cx)
                    })
                    .child(format!("Стр. {line} · Стлб. {column}")),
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
pub(super) fn cursor_position(editor: &EditorState) -> (usize, usize) {
    let text = editor.text();
    let at = editor.cursor();
    let line = text.byte_to_line_idx(at, LineType::LF);
    let start = text.line_to_byte_idx(line, LineType::LF);
    (
        line + 1,
        text.byte_to_utf16_idx(at) - text.byte_to_utf16_idx(start) + 1,
    )
}
impl Mode {
    fn id(self) -> &'static str {
        match self {
            Self::Reading => "reading",
            Self::Live => "live",
            Self::Source => "source",
        }
    }
}

impl Desk {
    fn status_snapshot(&self, w: &Window, cx: &App) -> serde_json::Value {
        use serde_json::json;
        let mut out = json!({"shown":self.appearance.status,"message":self.status.chars().take(512).collect::<String>(),"note":null});
        let Some(t) = self.visible_note().filter(|_| self.graph.is_none()) else {
            return out;
        };
        let linked = self.selected_link(false);
        let mirror = linked.and_then(|l| l.editor());
        let detached = t.popout.is_some() && linked.is_none();
        let editor = mirror.as_ref().unwrap_or(&t.e).read(cx);
        let id = t.e.entity_id();
        let composing = editor.is_composing();
        let mode = if detached {
            "detached"
        } else if linked.is_some() {
            "linked"
        } else {
            self.status_mode().id()
        };
        let editing = mirror.is_some() || (!detached && linked.is_none() && !self.preview());
        let cursor = if editing && !composing {
            let (line, column) = cursor_position(editor);
            Some(json!({"line":line,"columnUtf16":column,"selections":editor.selections().len()}))
        } else {
            None
        };
        let cells = if mode == "live" && !composing {
            t.live
                .dimensions(editor)
                .map(|(height, width)| json!({"rows":height,"columns":width}))
        } else {
            None
        };
        let width = w.viewport_size().width;
        let details = self.appearance.status && !detached && cells.is_none();
        let counts = if !self.appearance.status || !self.workspace.words || detached || composing {
            None
        } else if let Some(editor) = &mirror {
            self.sidebar.linked_status.snapshot(editor, &t.n.rev, cx)
        } else if linked.is_none() {
            t.counts
                .as_ref()
                .and_then(|c| c.snapshot(editor, &t.n.rev, self.preview()))
        } else {
            None
        };
        let saving = self.pending_save.as_ref().is_some_and(|p| p.contains(id));
        let can_change = linked.is_none()
            && !detached
            && !composing
            && !t.opening
            && !saving
            && t.conflict.is_none()
            && !self.mcp_dialog_open()
            && !cx.has_active_drag();
        let token = can_change.then(|| {
            mcp_session::digest_hex(
                &json!([
                    format!("{:p}/{:?}", Arc::as_ptr(&self.v), id),
                    t.n.path,
                    t.n.rev,
                    mode,
                    self.workspace.live,
                    mcp_session::digest_hex(&editor.value())
                ])
                .to_string(),
            )
        });
        out["note"] = json!({"path":t.n.path,"mode":mode,"editorDefault":if self.workspace.live{"live"}else{"source"},
            "composing":composing,"conflict":t.conflict.is_some(),"saving":saving,"draft":t.draft.is_some(),
            "cursor":cursor,"tableSelection":cells,"counts":counts,"outgoingSaved":t.n.links.len(),
            "cursorVisible":details && width>=px(900.) && editing,"countsVisible":details && self.workspace.words && width>=px(610.) && counts.is_some(),
            "linksVisible":details && width>=px(760.) && (self.enabled(&Cmd::Backlinks)||self.enabled(&Cmd::Outgoing)),
            "modeToken":token});
        out
    }

    pub(super) fn mcp_status(
        &mut self,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let current = self.status_snapshot(w, cx);
        if name == "desktop_status" {
            return Ok(current);
        }
        if !a["token"].is_string() || a["token"] != current["note"]["modeToken"] {
            return Err("Active note, mode or buffer changed or busy. Refresh desktop_status.");
        }
        let mode = match a["mode"].as_str() {
            Some("reading") => Mode::Reading,
            Some("live") => Mode::Live,
            Some("source") => Mode::Source,
            _ => return Err("Expected reading, live or source"),
        };
        let t = self
            .tabs
            .get(self.active)
            .ok_or("Focus a main note first")?;
        let id = t.e.entity_id();
        if self.status_mode() != mode {
            if self.v.changed(&t.n.path, &t.n.rev) {
                return Err("Note changed on disk. Resolve the change first.");
            }
            self.set_status_mode(id, mode, w, cx);
        }
        let mut after = self.status_snapshot(w, cx);
        after["applied"] = serde_json::json!(
            after["note"]["mode"] == mode.id()
                && self.visible_note().is_some_and(|t| t.e.entity_id() == id)
        );
        Ok(after)
    }
}
