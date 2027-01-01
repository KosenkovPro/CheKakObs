use super::*;
use ropey::LineType;

pub(crate) struct BarStyle {
    background: Rgba,
    text: Rgba,
    border: Rgba,
    font: f32,
    widths: [f32; 4],
    radii: [f32; 4],
    position: &'static str,
    scroll_padding: Option<f32>,
}

impl BarStyle {
    pub(crate) fn new(colors: &vault::theme_colors::Colors, light: bool) -> Self {
        let color = |key: &str, fallback: &str, day, night| {
            colors
                .get(light, key)
                .or_else(|| colors.get(light, fallback))
                .map(rgba)
                .unwrap_or_else(|| rgb(if light { day } else { night }))
        };
        let (font, widths, radii) = colors.tasks(light).status_metrics();
        let (position, scroll_padding) = colors.tasks(light).status_position(font);
        Self {
            background: color(
                "--status-bar-background",
                "--background-secondary",
                0xf6f6f6,
                0x262626,
            ),
            text: color(
                "--status-bar-text-color",
                "--text-muted",
                0x606060,
                0xb3b3b3,
            ),
            border: color(
                "--status-bar-border-color",
                "--background-modifier-border",
                0xdcdcdc,
                0x383838,
            ),
            font,
            widths,
            radii,
            position,
            scroll_padding,
        }
    }

    pub(crate) fn apply(&self, mut bar: Div) -> Div {
        let [top, right, bottom, left] = self.widths.map(|v| Some(px(v).into()));
        let edges = &mut bar.style().border_widths;
        edges.top = top;
        edges.right = right;
        edges.bottom = bottom;
        edges.left = left;
        let [tl, tr, br, bl] = self.radii.map(px);
        bar.bg(self.background)
            .text_color(self.text)
            .text_size(px(self.font))
            .border_color(self.border)
            .rounded_tl(tl)
            .rounded_tr(tr)
            .rounded_br(br)
            .rounded_bl(bl)
    }

    pub(crate) fn layout(&self, bar: Div) -> Div {
        let bar = self.apply(bar);
        // Keep the viewport inset outside scrollable children, so that a
        // detached editor and the main split share the same bottom edge.
        if matches!(self.position, "absolute" | "fixed") {
            let reserve = self
                .scroll_padding
                .unwrap_or(self.font * 1.5 + 16. + self.widths[0] + self.widths[2]);
            div()
                .relative()
                .flex_none()
                .w_full()
                .h(px(reserve))
                .child(bar.absolute().bottom_0().right_0().max_w_full().occlude())
        } else {
            bar.flex_none()
                .when_some(self.scroll_padding, |row, h| row.min_h(px(h)))
        }
    }

    pub(crate) fn describe(&self) -> serde_json::Value {
        use crate::tree_style::hex;
        serde_json::json!({"background":hex(self.background),"text":hex(self.text),
            "border":hex(self.border),"fontSizePx":self.font,
            "borderWidthsPx":self.widths,"radiiPx":self.radii,
            "position":self.position,"scrollPaddingPx":self.scroll_padding})
    }
}

impl Desk {
    pub(crate) fn status_style(&self) -> BarStyle {
        BarStyle::new(&self.appearance.theme_colors, self.appearance.light)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Reading,
    Live,
    Source,
}
#[derive(Clone, Copy)]
pub(crate) struct Incoming {
    pub(crate) occurrences: usize,
    pub(crate) files: usize,
    pub(crate) skipped: usize,
}

impl Incoming {
    pub(crate) fn snapshot(self) -> serde_json::Value {
        serde_json::json!({"occurrences":self.occurrences,"files":self.files,"skipped":self.skipped})
    }

    pub(crate) fn badge(self) -> String {
        if self.skipped == 0 {
            self.occurrences.to_string()
        } else {
            format!("≥{}", self.occurrences)
        }
    }

    pub(crate) fn tooltip(self, lang: vault::UiLanguage) -> String {
        let mut text = format!(
            "{} · {}   {} · {}",
            lang.text("Обратные ссылки", "Backlinks"),
            self.occurrences,
            lang.text("Файлы", "Files"),
            self.files
        );
        if self.skipped > 0 {
            text.push_str(&format!(
                "   {} · {}",
                lang.text("Пропущено", "Skipped"),
                self.skipped
            ));
        }
        text
    }
}

impl Mode {
    pub(crate) fn icon(self) -> Icon {
        match self {
            Self::Reading => Icon::Read,
            Self::Live => Icon::New,
            Self::Source => Icon::CodeBlock,
        }
    }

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
        } else if self.active_live() {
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
            && self.live_for(id) != (mode == Mode::Live)
            && let Err(error) = self.change_note_mode(id, mode == Mode::Live, cx)
        {
            self.status = error;
            cx.notify();
        }
    }

    pub(super) fn table_copy_label(&self, rows: usize, columns: usize) -> String {
        let lang = self.appearance.language;
        format!(
            "{} {rows} × {columns}  ·  {}",
            lang.text("Ячейки", "Cells"),
            lang.text("Копировать", "Copy")
        )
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
        } else if linked.is_none()
            && let Some(label) = self.save_label(t, cx)
        {
            row = row.child(label);
        }
        let editing =
            !editor.is_composing() && (mirror.is_some() || (linked.is_none() && !self.preview()));
        if editing && linked.is_none() && self.workspace.vim_mode {
            row = row.child(div().text_color(self.accent()).px_1().child(t.vim.label()));
        }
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
            let visit = linked.map(|l| l.visit_id);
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
                        if s.selected_link(false).map(|l| l.visit_id) == visit
                            && s.visible_note().is_some_and(|t| t.e.entity_id() == id)
                            && s.enabled(&Cmd::GoToLine)
                        {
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
            let visit = linked.map(|l| l.visit_id);
            let incoming = self.status_backlinks(t);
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
                            .when(outgoing, |d| {
                                d.child(self.sidebar.outgoing_count.badge(editor))
                            })
                            .when_some(incoming.filter(|_| !outgoing), |d, c| d.child(c.badge()))
                            .tooltip(move |w, cx| {
                                let tip = if outgoing {
                                    lang.text(
                                        "Исходящие ссылки в текущем тексте",
                                        "Outgoing links in current text",
                                    )
                                    .to_owned()
                                } else {
                                    incoming.map_or_else(|| title.to_owned(), |c| c.tooltip(lang))
                                };
                                gpui_component::tooltip::Tooltip::new(tip).build(w, cx)
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.selected_link(false).map(|l| l.visit_id) == visit
                                    && s.visible_note().is_some_and(|t| t.e.entity_id() == id)
                                    && s.enabled(&command)
                                {
                                    s.action(command.clone(), w, cx);
                                }
                            })),
                    );
                }
            }
        }
        if words::counts_visible(width) && self.workspace.words && !editor.is_composing() {
            let compact = words::counts_compact(width);
            row = if linked.is_some() {
                row.child(self.linked_counts(compact))
            } else if self.preview() && self.reading_count.selected() {
                row.child(self.reading_count.label(lang, compact))
            } else {
                row.child(t.status_counts(lang, compact))
            };
        }
        if let Some(link) = linked {
            let expected = std::rc::Rc::downgrade(link);
            return row.child(
                div()
                    .id("status-linked")
                    .role(Role::Button)
                    .aria_label(lang.text("Редактировать здесь", "Edit here"))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .child(self.glyph(Icon::SwitchEditor, 14.))
                    .when(width >= px(520.), |d| {
                        d.child(lang.text("Связанный вид", "Linked view"))
                    })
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
        } else if self.active_live() {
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
                .child(self.glyph(current.icon(), 14.))
                .when(width >= px(520.), |d| d.child(current.label(lang)))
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
    focus: bool,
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
    activate_position(editor, index, focus, w, cx)?;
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
        if focus {
            field.focus(w, cx);
        }
        Ok(())
    })?;
    w.refresh();
    Ok(())
}

// Content positions are relative to the owning Markdown buffer. Rows of a
// transclusion report the parent's embed, never a byte in the embedded file.
pub(crate) fn viewport_snapshot(
    editor: &EditorState,
    reading: Option<&reading::Viewport>,
) -> Option<serde_json::Value> {
    use serde_json::json;
    if editor.is_composing() {
        return None;
    }
    let text = editor.committed_text();
    let (scroll, (byte, part), unit) = if let Some(viewport) = reading {
        let source = viewport.painted_source()?;
        if !ropey::extra::esoterica::ropes_are_instances(&source, text) && &source != text {
            return None;
        }
        (
            -f64::from(f32::from(viewport.offset().y)),
            viewport.sync_anchor()?,
            "block",
        )
    } else {
        editor.visible_row_range()?;
        let (position, block) = editor.saved_viewport_anchor();
        let scroll = -editor.scroll_y_f64();
        let position = position.or_else(|| (scroll <= 0.).then_some((0, 0)))?;
        (scroll, position, if block { "block" } else { "text" })
    };
    if byte > text.len() || !text.is_char_boundary(byte) {
        return None;
    }
    let (line, column_utf16, column) = cursor_coordinates(text, byte);
    Some(
        json!({"scrollY":scroll.max(0.),"byte":byte,"line":line,"columnUtf16":column_utf16,
        "column":column,"fraction":part,"unit":unit}),
    )
}

pub(super) fn cursor_snapshot(editor: &EditorState) -> serde_json::Value {
    let (line, column_utf16, column) = cursor_coordinates(editor.text(), editor.cursor());
    let (total, fragments, primary) = editor.selection_summary();
    serde_json::json!({"line":line,"columnUtf16":column_utf16,"column":column,"selections":total,
        "primaryIndex":primary,"carets":total-fragments,"selectedFragments":fragments})
}

pub(super) fn cursor_position(editor: &EditorState) -> (usize, usize) {
    let (line, column, _) = cursor_coordinates(editor.text(), editor.cursor());
    (line, column)
}

// The status bar and go-to-line use UTF-16. Keep the scalar column for
// consumers which index text by Unicode scalar instead of UTF-16 unit.
pub(crate) fn cursor_coordinates(
    text: &gpui_component::input::Rope,
    at: usize,
) -> (usize, usize, usize) {
    let line = text.byte_to_line_idx(at, LineType::LF);
    let start = text.line_to_byte_idx(line, LineType::LF);
    (
        line + 1,
        text.byte_to_utf16_idx(at) - text.byte_to_utf16_idx(start) + 1,
        text.byte_to_char_idx(at) - text.byte_to_char_idx(start) + 1,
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
    pub(super) fn main_status_message(&self, cx: &App) -> String {
        if !self.preview()
            && !self.special_view()
            && self.graph.is_none()
            && let Some(t) = self.visible_note().filter(|t| t.conflict.is_none())
            && let Some(error) = t.e.read(cx).search_session().matcher.replacement_error()
        {
            return self.replacement_message(error);
        }
        self.status.clone()
    }

    pub(crate) fn replacement_message(&self, error: &str) -> String {
        match self.appearance.language {
            vault::UiLanguage::Ru => format!("Замена отменена · {error}"),
            vault::UiLanguage::En => {
                "Replacement rejected · Check frontmatter, size and replacement text".into()
            }
        }
    }

    fn status_snapshot(&self, w: &Window, cx: &App) -> serde_json::Value {
        use serde_json::json;
        let mut out = json!({"launchRelay":self.launch_relay.name(),"vaultIdBound":!self.workspace.uri_vault_id.is_empty(),"vaultLease":self.vault_lease.is_some(),"windowTitle":self.main_window_title(),"style":self.status_style().describe(),"index":self.index_snapshot(),"shown":self.appearance.status,"message":self.main_status_message(cx).chars().take(512).collect::<String>(),"note":null});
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
        } else if mode == "reading"
            && let Some(sample) = self.reading_sample(t, cx)
        {
            self.reading_count.snapshot(&sample)
        } else if linked.is_none() {
            t.counts
                .as_ref()
                .and_then(|c| c.snapshot(editor, &t.n.rev, self.preview()))
        } else {
            None
        };
        let saving = self.pending_save.as_ref().is_some_and(|p| p.contains(id));
        let base_edit = self.embeds.bases.unfinished_input() || self.pending_live_base(id);
        let can_change = linked.is_none()
            && !base_edit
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
                    t.live_override,
                    mcp_session::digest_hex(&editor.value())
                ])
                .to_string(),
            )
        });
        out["note"] = json!({"path":t.n.path,"save":self.save_snapshot(t,cx),"mode":mode,"livePreview":self.note_live(t),"liveOverride":t.live_override,"editorDefault":if self.workspace.live{"live"}else{"source"},
            "composing":composing,"conflict":t.conflict.is_some(),"saving":saving,"draft":t.draft.is_some(),
            "viewport":if editing {viewport_snapshot(editor,None)} else if mode == "reading" {
                viewport_snapshot(editor,Some(&t.reading_scroll))
            } else {None},
            "cursor":cursor,"tableSelection":cells,"counts":counts,"outgoingSaved":t.n.links.len(),"outgoingCurrent":self.sidebar.outgoing_count.get(editor),
            "backlinksReport":self.status_backlinks(t).map(|c| c.snapshot()),"modeVisible":self.appearance.status && !detached && cells.is_none(),
            "primaryVisible":details && width>=px(610.) && editing && !composing && editor.selection_summary().0>1,
            "cursorVisible":details && width>=px(900.) && editing && !composing,"countsVisible":details && words::counts_visible(width) && counts.is_some(),
            "countsCompact":details && words::counts_visible(width) && words::counts_compact(width) && counts.is_some(),
            "linksVisible":details && width>=px(760.) && (self.enabled(&Cmd::Backlinks)||self.enabled(&Cmd::Outgoing)),
            "embeddedBasePending":base_edit,"modeToken":token});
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
        let live_override = pane.live_override();
        let live = live_override.unwrap_or(self.workspace.live);
        let mode = if pane.state.reading {
            Mode::Reading
        } else if live {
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
        let base_edit = pane.embeds.bases.unfinished_input();
        let ready = !composing
            && !base_edit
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
                    live_override,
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
        Ok(
            json!({"index":self.index_snapshot(),"shown":false,"split":true,"message":"","note":{
                "path":t.n.path,"save":self.save_snapshot(t,cx),"mode":mode.id(),"livePreview":live,"liveOverride":live_override,"editorDefault":if self.workspace.live {"live"} else {"source"},
                "composing":composing,"conflict":t.conflict.is_some(),"saving":saving,"draft":t.draft.is_some(),
                "viewport":viewport_snapshot(editor,pane.state.reading.then_some(&pane.scroll)),
                "cursor":cursor,"tableSelection":cells,"counts":null,"outgoingSaved":t.n.links.len(),"outgoingCurrent":null,
                "backlinksReport":self.status_backlinks(t).map(|c| c.snapshot()),"modeVisible":false,
                "primaryVisible":false,"cursorVisible":false,"countsVisible":false,"countsCompact":false,"linksVisible":false,"embeddedBasePending":base_edit,"modeToken":token
            }}),
        )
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
                && self.live_in_pane(target) != (mode == Mode::Live)
                && target.pane(self).is_some_and(|p| {
                    p.mirror.entity_id() == owner && !p.state.reading && p.state.selected == path
                })
            {
                self.change_split_mode(target, &path, mode == Mode::Live, cx)?;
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
