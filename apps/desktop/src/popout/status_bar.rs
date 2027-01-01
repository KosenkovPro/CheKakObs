use super::*;
use crate::status::{Mode, cursor_position};
use palette::{Source, Target};
use serde_json::{Value, json};

impl Popout {
    fn window_mode(&self, d: &Desk, id: EntityId) -> Mode {
        if self.readers.contains_key(&id) {
            Mode::Reading
        } else if d.live_for(id) {
            Mode::Live
        } else {
            Mode::Source
        }
    }

    fn mode_available(&self, d: &Desk, t: &Tab, w: &Window, cx: &App) -> bool {
        let h = w.window_handle();
        let id = t.e.entity_id();
        self.id == Some(id)
            && Target::current(d, h) == Some(Target::Editor(id))
            && !d.window_base_edit(h, id)
            && !d.pending_live_base(id)
            && d.has_window(h)
            && t.in_window(h)
            && !t.opening
            && t.conflict.is_none()
            && !t.e.read(cx).is_composing()
            && !t.picture_paste.pending()
            && !d.pending_save.as_ref().is_some_and(|job| job.contains(id))
            && d.rename.is_none()
            && d.sidebar.cleanup.is_none()
            && !d.mcp_other_dialog_except_history()
            && !cx.has_active_drag()
            && self.palette.is_none()
            && self.field_sheet.is_none()
            && self.link_choice.is_none()
            && self.picture.is_none()
            && self.blank.quick.is_none()
            && !self.search.input.read(cx).is_composing()
            && !self.blank.input.read(cx).is_composing()
            && !d.window_slides.contains_key(&h.window_id())
            && !d.tag_filter_composing(Some(h.window_id()), cx)
            && !d
                .window_mentions
                .get(&h.window_id())
                .is_some_and(|r| r.index.composing(cx) || r.report_composing(cx))
    }

    fn change_window_mode(
        &mut self,
        id: EntityId,
        mode: Mode,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let h = w.window_handle();
        let desk = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = desk.read(cx);
        let t = d
            .window_tab(h)
            .filter(|t| t.e.entity_id() == id && self.mode_available(d, t, w, cx))
            .ok_or("Select the original note and finish current input first")?;
        let old = self.window_mode(d, id);
        if old == mode {
            return Ok(());
        }
        if d.v.changed(&t.n.path, &t.n.rev) {
            return Err("Note changed on disk. Resolve the change first.");
        }
        if mode != Mode::Reading && d.live_for(id) != (mode == Mode::Live) {
            desk.update(cx, |d, cx| d.change_note_mode(id, mode == Mode::Live, cx))
                .map_err(|_| "Could not change editor mode")?;
        }
        if (old == Mode::Reading) != (mode == Mode::Reading) {
            self.toggle_reader(w, cx);
        }
        cx.notify();
        Ok(())
    }

    fn select_window_mode(
        &mut self,
        id: EntityId,
        mode: Mode,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.change_window_mode(id, mode, w, cx).is_err() {
            self.format_error =
                Some("Не удалось сменить режим. Проверьте заметку и завершите ввод.".into());
            cx.notify();
        } else {
            self.format_error = None;
        }
    }

    pub(super) fn window_cells(&self, d: &Desk, w: &Window, cx: &App) -> Option<(usize, usize)> {
        let h = w.window_handle();
        let Target::Editor(id) = Target::current(d, h)? else {
            return None;
        };
        if self.window_mode(d, id) != Mode::Live {
            return None;
        }
        let t = d.window_tab(h)?;
        let editor = t.e.read(cx);
        if editor.is_composing() {
            return None;
        }
        t.live.dimensions(editor)
    }

    pub(super) fn window_status_controls(&self, d: &Desk, w: &Window, cx: &Context<Self>) -> Div {
        let lang = d.appearance.language;
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .whitespace_nowrap();
        let h = w.window_handle();
        let Some(target) = Target::current(d, h) else {
            return row;
        };
        let Some((t, visit)) = target.note(d, h) else {
            return row;
        };
        let id = t.e.entity_id();
        let width = w.viewport_size().width;
        let hover = d.chrome_hover();
        let mode = self.window_mode(d, id);
        let linked = matches!(target, Target::Blank(_));
        let incoming = d.status_backlinks(t);
        let command = |key: &'static str, label: &'static str, cmd: Cmd| {
            let tip = match cmd {
                Cmd::GoToLine => lang
                    .text(
                        "Перейти к строке · Столбец в UTF-16",
                        "Go to line · UTF-16 column",
                    )
                    .to_owned(),
                Cmd::Backlinks => incoming.map_or_else(|| label.to_owned(), |c| c.tooltip(lang)),
                Cmd::Outgoing => lang
                    .text(
                        "Исходящие ссылки в текущем тексте",
                        "Outgoing links in current text",
                    )
                    .to_owned(),
                _ => label.to_owned(),
            };
            div()
                .id(key)
                .role(Role::Button)
                .aria_label(label)
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                })
                .cursor_pointer()
                .rounded_sm()
                .px_1()
                .hover(move |e| e.bg(hover))
                .on_click(cx.listener(move |p, _, w, cx| {
                    if p.desk
                        .read_with(cx, |d, cx| {
                            Target::current(d, h) == Some(target)
                                && (!matches!(cmd, Cmd::Cells(crate::live_table::Cells::CopyRange))
                                    || p.window_cells(d, w, cx).is_some())
                                && target.note(d, h).is_some_and(|(t, current)| {
                                    t.e.entity_id() == id && current == visit
                                })
                        })
                        .unwrap_or(false)
                    {
                        p.window_command(cmd.clone(), Source::Status, w, cx);
                    }
                }))
        };
        if d.workspace.vim_mode && matches!(target, Target::Editor(_)) && mode != Mode::Reading {
            row = row.child(div().text_color(d.accent()).px_1().child(t.vim.label()));
        }
        if let Some((rows, columns)) = self.window_cells(d, w, cx) {
            let label = d.table_copy_label(rows, columns);
            row = row.child(
                command(
                    "window-table-selection",
                    lang.text("Копировать ячейки", "Copy cells"),
                    Cmd::Cells(crate::live_table::Cells::CopyRange),
                )
                .aria_label(label.clone())
                .text_color(d.accent())
                .child(label),
            );
        } else {
            let cursor_editor = match target {
                Target::Blank(i) => d.linked_tab(h, i).and_then(|l| l.editor()),
                Target::Editor(_) if mode != Mode::Reading => Some(t.e.clone()),
                _ => None,
            };
            if let Some(editor) = cursor_editor.filter(|e| !e.read(cx).is_composing()) {
                let (total, _, primary) = editor.read(cx).selection_summary();
                if width >= px(610.) && total > 1 {
                    let badge = format!("{}/{total}", primary + 1);
                    row = row.child(
                        command(
                            "window-primary",
                            lang.text("Следующий основной курсор", "Make next cursor primary"),
                            Cmd::CycleCursor(true),
                        )
                        .child(badge),
                    );
                }
                if width >= px(1080.) {
                    let (line, col) = cursor_position(editor.read(cx));
                    row = row.child(
                        command(
                            "window-cursor",
                            lang.text("Перейти к строке", "Go to line"),
                            Cmd::GoToLine,
                        )
                        .child(format!(
                            "{} {line} · {} {col}",
                            lang.text("Стр.", "Ln"),
                            lang.text("Стлб.", "Col")
                        )),
                    );
                }
            }
            if width >= px(940.) {
                if d.workspace.backlinks {
                    row = row.child(
                        command(
                            "window-incoming",
                            lang.text("Обратные ссылки", "Backlinks"),
                            Cmd::Backlinks,
                        )
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(d.glyph(Icon::Incoming, 15.))
                        .when_some(incoming, |button, count| button.child(count.badge())),
                    );
                }
                if d.workspace.outgoing {
                    let mirror = match target {
                        Target::Blank(i) => d.linked_tab(h, i).and_then(|l| l.editor()),
                        Target::Editor(_) => None,
                    };
                    let editor = mirror.as_ref().unwrap_or(&t.e).read(cx);
                    row = row.child(
                        command(
                            "window-outgoing",
                            lang.text("Исходящие ссылки", "Outgoing links"),
                            Cmd::Outgoing,
                        )
                        .flex()
                        .gap_1()
                        .child(d.glyph(Icon::Outgoing, 15.))
                        .child(self.outgoing_count.badge(editor)),
                    );
                }
            }
        }
        if linked {
            return row.child(
                command(
                    "window-linked-edit",
                    lang.text("Редактировать здесь", "Edit here"),
                    Cmd::Read,
                )
                .flex()
                .items_center()
                .gap_1()
                .child(d.glyph(Icon::SwitchEditor, 14.))
                .when(width >= px(520.), |button| {
                    button.child(lang.text("Связанный вид", "Linked view"))
                }),
            );
        }
        let next = if mode != Mode::Reading {
            Mode::Reading
        } else if d.live_for(id) {
            Mode::Live
        } else {
            Mode::Source
        };
        let owner = cx.weak_entity();
        row.child(
            div()
                .id("window-mode")
                .role(Role::Button)
                .aria_label(mode.label(lang))
                .flex()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .rounded_sm()
                .px_1()
                .hover(move |e| e.bg(hover))
                .child(d.glyph(mode.icon(), 14.))
                .when(width >= px(520.), |button| button.child(mode.label(lang)))
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(lang.text(
                        "Чтение или правка · Правая кнопка — выбор режима",
                        "Toggle reading view · Right-click to choose a mode",
                    ))
                    .build(w, cx)
                })
                .on_click(cx.listener(move |p, _, w, cx| p.select_window_mode(id, next, w, cx)))
                .context_menu(move |mut menu, _, _| {
                    for choice in [Mode::Reading, Mode::Live, Mode::Source] {
                        let owner = owner.clone();
                        menu = menu.item(
                            PopupMenuItem::new(choice.label(lang))
                                .checked(mode == choice)
                                .on_click(move |_, w, cx| {
                                    let _ = owner.update(cx, |p, cx| {
                                        p.select_window_mode(id, choice, w, cx)
                                    });
                                }),
                        );
                    }
                    menu
                }),
        )
    }

    fn status_snapshot(
        &self,
        id: EntityId,
        slot: Option<usize>,
        w: &Window,
        cx: &App,
    ) -> chekakobs_mcp::Reply {
        let h = w.window_handle();
        let desk = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = desk.read(cx);
        let target = slot.map_or(Target::Editor(id), Target::Blank);
        if !d.has_window(h) || Target::current(d, h) != Some(target) {
            return Err("Focus the requested note first");
        }
        let (t, _) = target
            .note(d, h)
            .filter(|(t, _)| t.e.entity_id() == id)
            .ok_or("Note changed")?;
        let mirror = slot.and_then(|i| d.linked_tab(h, i)?.editor());
        let editor = mirror.as_ref().unwrap_or(&t.e).read(cx);
        let linked = slot.is_some();
        let mode = if linked {
            "linked"
        } else {
            self.window_mode(d, id).id()
        };
        let editing = mirror.is_some() || !linked && mode != "reading";
        let composing = editor.is_composing();
        let cursor = (editing && !composing).then(|| crate::status::cursor_snapshot(editor));
        let cells = self
            .window_cells(d, w, cx)
            .map(|(rows, columns)| json!({"rows":rows,"columns":columns}));
        let width = w.viewport_size().width;
        let ordered = d.window_tabs(h);
        let details =
            d.appearance.status && !ordered.iter().any(|t| t.conflict.is_some()) && cells.is_none();
        let counts = if !d.appearance.status
            || !d.workspace.words
            || composing
            || !words::counts_visible(width)
        {
            None
        } else if let Some(q) = &mirror {
            self.linked_status.snapshot(q, &t.n.rev, cx)
        } else if mode == "reading"
            && let Some(r) = self.readers.get(&id)
            && let Some(sample) = self.reading_count.sample(
                d,
                &self.reader_selection,
                &r.sources,
                &r.rows,
                r.current_for(t, cx),
            )
        {
            self.reading_count.snapshot(&sample)
        } else if !linked {
            t.window_selection
                .as_ref()
                .or(t.counts.as_ref())
                .and_then(|c| c.snapshot(editor, &t.n.rev, mode == "reading"))
        } else {
            None
        };
        let saving = d.pending_save.as_ref().is_some_and(|job| job.contains(id));
        let token = (!linked && self.mode_available(d, t, w, cx)).then(|| {
            mcp_session::digest_hex(
                &json!([
                    "window-mode",
                    format!("{:p}/{:?}/{:?}", Arc::as_ptr(&d.v), h.window_id(), id),
                    t.n.path,
                    t.n.rev,
                    mode,
                    d.workspace.live,
                    t.live_override,
                    mcp_session::digest_hex(&editor.value())
                ])
                .to_string(),
            )
        });
        let message = self.status_message(
            d,
            linked,
            linked,
            Some(t),
            &ordered,
            self.readers.get(&id),
            cx,
        );
        Ok(
            json!({"index":d.index_snapshot(),"style":d.status_style().describe(),"shown":d.appearance.status,"message":message.chars().take(512).collect::<String>(),
            "window":format!("{:?}",h.window_id()),"note":{"path":t.n.path,"save":d.save_snapshot(t,cx),"mode":mode,
            "livePreview":d.note_live(t),"liveOverride":t.live_override,"editorDefault":if d.workspace.live{"live"}else{"source"},"composing":composing,
            "conflict":t.conflict.is_some(),"saving":saving,"draft":t.draft.is_some(),
            "viewport":if editing {crate::status::viewport_snapshot(editor,None)} else if mode=="reading" {
                self.readers.get(&id).filter(|r| r.current_for(t,cx))
                    .and_then(|r|crate::status::viewport_snapshot(editor,Some(&r.scroll)))
            } else {None},
            "cursor":cursor,"tableSelection":cells,"counts":counts,"outgoingSaved":t.n.links.len(),"outgoingCurrent":self.outgoing_count.get(editor),
            "backlinksReport":d.status_backlinks(t).map(|c| c.snapshot()),
            "modeVisible":d.appearance.status && !ordered.iter().any(|t| t.conflict.is_some()),
            "primaryVisible":details && width>=px(610.) && cursor.is_some() && editor.selection_summary().0>1,
            "cursorVisible":details && width>=px(1080.) && cursor.is_some(),
            "countsVisible":d.appearance.status && (linked || details) && counts.is_some(),
            "countsCompact":(linked || details) && counts.is_some() && words::counts_compact(width),
            "linksVisible":details && width>=px(940.) && (d.workspace.backlinks || d.workspace.outgoing),
            "embeddedBasePending":d.window_base_edit(h, id) || d.pending_live_base(id),
            "modeToken":token}}),
        )
    }

    pub(crate) fn window_status_mcp(
        &mut self,
        id: EntityId,
        slot: Option<usize>,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use gpui_component::WindowExt as _;
        let mut current = self.status_snapshot(id, slot, w, cx)?;
        if w.has_active_dialog(cx) {
            current["note"]["modeToken"] = Value::Null;
        }
        if name == "desktop_status" {
            return Ok(current);
        }
        if !a["token"].is_string() || current["note"]["modeToken"] != a["token"] {
            return Err(
                "Window, mode or buffer changed or busy. Refresh desktop_status with the same view.",
            );
        }
        let mode = Mode::parse(&a["mode"])?;
        self.change_window_mode(id, mode, w, cx)?;
        let mut after = self.status_snapshot(id, slot, w, cx)?;
        after["applied"] = json!(after["note"]["mode"] == mode.id());
        Ok(after)
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep layout inputs separate from the state of the rendered view"
    )]
    pub(super) fn status_message(
        &self,
        desk: &Desk,
        linked_active: bool,
        blank: bool,
        t: Option<&Tab>,
        ordered: &[&Tab],
        reader: Option<&reader::Reader>,
        cx: &App,
    ) -> String {
        let lang = desk.appearance.language;
        if linked_active {
            self.format_error.clone().unwrap_or_else(|| {
                lang.text("Связанный вид · только чтение", "Linked view · Read only")
                    .into()
            })
        } else if blank {
            self.format_error
                .clone()
                .unwrap_or_else(|| lang.text(stack::EMPTY_TITLE, "New tab").into())
        } else if let Some(error) = t.and_then(|t| t.conflict.as_ref()) {
            error.clone()
        } else if t.is_some_and(|tab| tab.picture_paste.pending()) {
            lang.text("Подготовка изображения…", "Preparing image…")
                .into()
        } else if reader.is_none()
            && let Some(error) =
                t.and_then(|tab| tab.e.read(cx).search_session().matcher.replacement_error())
        {
            desk.replacement_message(error)
        } else if let Some(err) = &self.format_error {
            err.clone()
        } else if let Some(error) = reader.and_then(|r| r.error.as_ref()) {
            error.clone()
        } else if reader.is_some_and(|r| r.loading) {
            lang.text("Обновление страницы…", "Refreshing page…").into()
        } else if ordered.iter().any(|tab| tab.e.read(cx).is_composing()) {
            lang.text(
                "Завершите ввод перед сохранением или закрытием",
                "Finish typing before saving or closing",
            )
            .into()
        } else {
            t.and_then(|tab| desk.save_label(tab, cx))
                .unwrap_or(lang.text("Сохранено", "Saved"))
                .into()
        }
    }
}
