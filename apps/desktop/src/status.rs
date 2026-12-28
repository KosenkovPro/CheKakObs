use super::*;
use ropey::LineType;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Reading,
    Live,
    Source,
}
impl Mode {
    pub(crate) fn label(self, lang: vault::UiLanguage) -> &'static str {
        match self {
            Self::Reading => lang.text("Чтение", "Reading view"),
            Self::Live => "Live Preview",
            Self::Source => lang.text("Исходник", "Source mode"),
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
        let lang = self.appearance.language;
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
            return row.child(lang.text("В отдельном окне", "In separate window"));
        }
        if t.conflict.is_some() {
            row = row.child(
                div()
                    .text_color(rgb(if self.appearance.light {
                        0xab3026
                    } else {
                        0xff9689
                    }))
                    .child(lang.text("Конфликт", "Conflict")),
            );
        } else if linked.is_none() && let Some(label) = self.save_label(t, cx) {
            row = row.child(label);
        }
        let editing =
            !editor.is_composing() && (mirror.is_some() || (linked.is_none() && !self.preview()));
        if editing && width >= px(610.) {
            let (total, _, primary) = editor.selection_summary();
            if total > 1 {
                let badge = div()
                    .id("status-primary")
                    .rounded_sm()
                    .px_1()
                    .child(format!("{}/{total}", primary + 1));
                let visit = linked.map(|l| l.visit_id);
                let label = match lang {
                    vault::UiLanguage::Ru => format!(
                        "Основной курсор {} из {total} · Перейти к следующему",
                        primary + 1
                    ),
                    vault::UiLanguage::En => {
                        format!("Primary cursor {} of {total} · Go to next", primary + 1)
                    }
                };
                row = row.child(
                    badge
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.selected_link(false).map(|l| l.visit_id) == visit
                                && s.visible_note().is_some_and(|t| t.e.entity_id() == id)
                                && s.enabled(&Cmd::CycleCursor(true))
                            {
                                s.action(Cmd::CycleCursor(true), w, cx);
                            }
                        })),
                );
            }
        }
        if width >= px(900.) && editing {
            let (line, column) = cursor_position(editor);
            row = row.child(
                div()
                    .id("status-cursor")
                    .role(Role::Button)
                    .aria_label(format!(
                        "{} · {line}, {} {column}",
                        lang.text("Перейти к строке", "Go to line"),
                        lang.text("столбец", "column")
                    ))
                    .cursor_pointer()
                    .rounded_sm()
                    .hover(move |d| d.bg(hover))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.visible_note().is_some_and(|t| t.e.entity_id() == id) {
                            s.start_line_jump(w, cx);
                        }
                    }))
                    .px_2()
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(lang.text(
                            "Перейти к строке · Столбец в UTF-16",
                            "Go to line · UTF-16 column",
                        ))
                        .build(w, cx)
                    })
                    .child(format!(
                        "{} {line} · {} {column}",
                        lang.text("Стр.", "Ln"),
                        lang.text("Стлб.", "Col")
                    )),
            );
        }
        if width >= px(760.) {
            for (key, icon, title, command) in [
                (
                    "status-backlinks",
                    Icon::Incoming,
                    lang.text("Обратные ссылки", "Backlinks"),
                    Cmd::Backlinks,
                ),
                (
                    "status-outgoing",
                    Icon::Outgoing,
                    lang.text("Исходящие ссылки", "Outgoing links"),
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
                                    lang.text(
                                        "Исходящие ссылки в сохранённой заметке",
                                        "Outgoing links in saved note",
                                    )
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
                row.child(t.status_counts(lang))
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
                    .child(lang.text("Связанный вид", "Linked view"))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(
                            lang.text("Редактировать здесь", "Edit here"),
                        )
                        .build(w, cx)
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
                .aria_label(current.label(lang))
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
                .child(current.label(lang))
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(lang.text(
                        "Чтение или правка · Правая кнопка — выбор режима",
                        "Toggle reading view · Right-click to choose a mode",
                    ))
                    .build(w, cx)
                })
                .on_click(cx.listener(move |s, _, w, cx| s.set_status_mode(id, next, w, cx)))
                .context_menu(move |mut menu, _, _| {
                    for mode in [Mode::Reading, Mode::Live, Mode::Source] {
                        let desk = desk.clone();
                        menu = menu.item(
                            PopupMenuItem::new(mode.label(lang))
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
pub(super) fn cycle_position(
    editor: &Entity<EditorState>,
    forward: bool,
    w: &mut Window,
    cx: &mut App,
) -> vault::Result<String> {
    if cx.has_active_drag() {
        return Err("Завершите перетаскивание".into());
    }
    let (total, _, primary) = editor.read(cx).selection_summary();
    if total < 2 {
        return Err("В редакторе только один курсор".into());
    }
    let index = if forward {
        primary + 1
    } else {
        primary + total - 1
    } % total;
    activate_position(editor, index, true, w, cx)?;
    Ok(format!("Основной курсор · {} из {total}", index + 1))
}

pub(super) fn activate_position(
    editor: &Entity<EditorState>,
    index: usize,
    focus: bool,
    w: &mut Window,
    cx: &mut App,
) -> Result<(), &'static str> {
    editor.update(cx, |field, cx| {
        if !field.activate_selection(index, cx) {
            return Err("Позиция недоступна или идёт ввод текста");
        }
        groups::reveal_selection(field, &field.selected_range(), cx);
        if focus { field.focus(w, cx); }
        Ok(())
    })?;
    w.refresh();
    Ok(())
}

pub(super) fn cursor_snapshot(editor: &EditorState) -> serde_json::Value {
    let (line, column) = cursor_position(editor);
    let (total, fragments, primary) = editor.selection_summary();
    serde_json::json!({"line":line,"columnUtf16":column,"selections":total,
        "primaryIndex":primary,"carets":total-fragments,"selectedFragments":fragments})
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
    pub(crate) fn parse(value: &serde_json::Value) -> Result<Self, &'static str> {
        match value.as_str() {
            Some("reading") => Ok(Self::Reading),
            Some("live") => Ok(Self::Live),
            Some("source") => Ok(Self::Source),
            _ => Err("Expected reading, live or source"),
        }
    }
    pub(crate) fn id(self) -> &'static str {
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
            Some(cursor_snapshot(editor))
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
            && !self.reader_find.as_ref().is_some_and(|f| f.composing(cx))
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
        out["note"] = json!({"path":t.n.path,"save":self.save_snapshot(t,cx),"mode":mode,"editorDefault":if self.workspace.live{"live"}else{"source"},
            "composing":composing,"conflict":t.conflict.is_some(),"saving":saving,"draft":t.draft.is_some(),
            "cursor":cursor,"tableSelection":cells,"counts":counts,"outgoingSaved":t.n.links.len(),
            "primaryVisible":details && width>=px(610.) && editing && !composing && editor.selection_summary().0>1,
            "cursorVisible":details && width>=px(900.) && editing && !composing,"countsVisible":details && self.workspace.words && width>=px(610.) && counts.is_some(),
            "linksVisible":details && width>=px(760.) && (self.enabled(&Cmd::Backlinks)||self.enabled(&Cmd::Outgoing)),
            "modeToken":token});
        out
    }

    fn split_status(
        &self,
        target: PaneTarget,
        view: &serde_json::Value,
        cx: &App,
    ) -> chekakobs_mcp::Reply {
        use serde_json::json;
        let pane = target.pane(self).ok_or("Split group changed")?;
        let t = self
            .tabs
            .iter()
            .find(|t| t.n.path == pane.state.selected)
            .ok_or("Note unavailable")?;
        let editor = pane.mirror.read(cx);
        let mode = if pane.state.reading {
            Mode::Reading
        } else if self.workspace.live {
            Mode::Live
        } else {
            Mode::Source
        };
        let composing = editor.is_composing()
            || t.e.read(cx).is_composing()
            || pane.reader_find.as_ref().is_some_and(|f| f.composing(cx));
        let saving = self
            .pending_save
            .as_ref()
            .is_some_and(|p| p.contains(t.e.entity_id()));
        let ready = !composing
            && !saving
            && !t.opening
            && t.conflict.is_none()
            && !self.jump_busy(cx)
            && !self.mcp_dialog_open()
            && !cx.has_active_drag();
        let token = ready.then(|| {
            mcp_session::digest_hex(
                &json!([
                    format!(
                        "{:p}/{:?}/{:?}",
                        Arc::as_ptr(&self.v),
                        pane.mirror.entity_id(),
                        t.e.entity_id()
                    ),
                    view,
                    t.n.path,
                    t.n.rev,
                    mode.id(),
                    self.workspace.live,
                    mcp_session::digest_hex(&t.e.read(cx).value()),
                    mcp_session::digest_hex(&editor.value())
                ])
                .to_string(),
            )
        });
        let cursor = (!pane.state.reading && !composing).then(|| cursor_snapshot(editor));
        let cells = if mode == Mode::Live && !composing {
            pane.live
                .dimensions(editor)
                .map(|(height, width)| json!({"rows":height,"columns":width}))
        } else {
            None
        };
        Ok(json!({"shown":false,"split":true,"message":"","note":{
            "path":t.n.path,"save":self.save_snapshot(t,cx),"mode":mode.id(),"editorDefault":if self.workspace.live {"live"} else {"source"},
            "composing":composing,"conflict":t.conflict.is_some(),"saving":saving,"draft":t.draft.is_some(),
            "cursor":cursor,"tableSelection":cells,"counts":null,"outgoingSaved":t.n.links.len(),
            "primaryVisible":false,"cursorVisible":false,"countsVisible":false,"linksVisible":false,"modeToken":token
        }}))
    }

    pub(super) fn mcp_split_status(
        &mut self,
        target: PaneTarget,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let before = self.split_status(target, &a["view"], cx)?;
        if name == "desktop_status" {
            return Ok(before);
        }
        if !a["token"].is_string() || a["token"] != before["note"]["modeToken"] {
            return Err("Split view changed or busy. Refresh desktop_status.");
        }
        let mode = Mode::parse(&a["mode"])?;
        let pane = target.pane(self).ok_or("Split group changed")?;
        let owner = pane.mirror.entity_id();
        let path = pane.state.selected.clone();
        let reading = pane.state.reading;
        if before["note"]["mode"] != mode.id() {
            let t = self
                .tabs
                .iter()
                .find(|t| t.n.path == path)
                .ok_or("Note unavailable")?;
            if self.v.changed(&path, &t.n.rev) {
                return Err("Note changed on disk. Resolve the change first.");
            }
            if reading != (mode == Mode::Reading) {
                self.toggle_reader(target, w, cx);
            }
            if mode != Mode::Reading
                && self.workspace.live != (mode == Mode::Live)
                && target.pane(self).is_some_and(|p| {
                    p.mirror.entity_id() == owner && !p.state.reading && p.state.selected == path
                })
            {
                self.change_setting(settings::Setting::Live, w, cx)
                    .map_err(|_| "Could not persist editor preference. Refresh desktop_status.")?;
            }
        }
        if !target
            .pane(self)
            .is_some_and(|p| p.mirror.entity_id() == owner && p.state.selected == path)
        {
            return Err("Split group changed. Refresh desktop_views.");
        }
        let mut after = self.split_status(target, &a["view"], cx)?;
        after["applied"] = serde_json::json!(after["note"]["mode"] == mode.id());
        Ok(after)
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
        let mode = Mode::parse(&a["mode"])?;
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
