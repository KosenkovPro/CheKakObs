use super::*;
use crate::sidebar::link_cursor::{self, Cursor, Step};
use ropey::extra::esoterica::ropes_are_instances;
use rows::{Action, Entries};

const PAGE: usize = 100;

#[derive(Default)]
pub(crate) struct List {
    pub(super) visits: std::collections::HashMap<EntityId, super::navigation::Visit>,
    pub(crate) input: Option<Entity<InputState>>,
    current: Option<Snapshot>,
}
struct Snapshot {
    owner: EntityId,
    editor: EntityId,
    path: String,
    text: Rope,
    token: Arc<()>,
    enter: Option<sidebar::Enter<Modifiers>>,
    pending: Option<Task<()>>,
    _watch: Subscription,
    rows: Entries,
    cursor: Cursor,
    start: usize,
    limit: usize,
    expanded: Option<(usize, usize)>,
    scroll: ScrollHandle,
}
impl Snapshot {
    fn reset_list(&mut self) {
        self.enter = None;
        self.limit = PAGE;
        self.cursor.select(None);
        self.start = 0;
        self.expanded = None;
        self.scroll = ScrollHandle::new();
    }
    fn apply_step(&mut self, step: Step) {
        if self.start != step.start {
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        self.start = step.start;
        self.expanded = step.expanded;
        self.cursor.select(step.selected);
    }
}
impl List {
    pub(super) fn parsed(&self, t: &Tab, cx: &App) -> Option<Arc<Vec<rows::Entry>>> {
        let s = self.current.as_ref()?;
        (s.pending.is_none() && s.matches(t, &t.e, cx)).then(|| s.rows.data.clone())
    }
}
impl Snapshot {
    fn matches(&self, t: &Tab, editor: &Entity<EditorState>, cx: &App) -> bool {
        self.owner == t.e.entity_id()
            && self.editor == editor.entity_id()
            && self.path == t.n.path
            && ropes_are_instances(&self.text, editor.read(cx).committed_text())
    }
}

impl Desk {
    fn footnote_source(&self) -> Option<(&Tab, Entity<EditorState>)> {
        if !self.workspace.footnotes
            || !self.sidebar_visible()
            || !self.inspector_shows(RightTab::Footnotes)
        {
            return None;
        }
        let t = self
            .panel_note(RightTab::Footnotes)
            .filter(|t| !t.opening)?;
        Some((
            t,
            self.linked_editor(t.e.entity_id())
                .unwrap_or_else(|| t.e.clone()),
        ))
    }
    pub(crate) fn sync_footnotes(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((t, editor)) = self.footnote_source() else {
            self.footnote_list.borrow_mut().current = None;
            return;
        };
        let mut list = self.footnote_list.borrow_mut();
        if list
            .current
            .as_ref()
            .is_some_and(|s| s.matches(t, &editor, cx))
        {
            return;
        }
        if list.input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(
                        self.appearance
                            .language
                            .text("Найти сноску", "Find footnote"),
                    )
                    .default_value(self.sidebar.saved.footnotes.clone())
            });
            cx.subscribe(
                &input,
                |d, q, event: &gpui_component::input::InputEvent, cx| {
                    if matches!(event, gpui_component::input::InputEvent::Change) {
                        let mut list = d.footnote_list.borrow_mut();
                        if list.input.as_ref() != Some(&q) {
                            return;
                        }
                        if let Some(s) = &mut list.current {
                            s.reset_list();
                        }
                        cx.notify();
                    }
                },
            )
            .detach();
            list.input = Some(input);
        }
        let text = editor.read(cx).committed_text().clone();
        let token = Arc::new(());
        let weak = Arc::downgrade(&token);
        let source = text.clone();
        let pending = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(90))
                .await;
            if weak.strong_count() == 0 {
                return;
            }
            let rows = cx
                .background_executor()
                .spawn(async move { rows::parse(&source.to_string()) })
                .await;
            let _ = this.update(cx, |d, cx| {
                let mut list = d.footnote_list.borrow_mut();
                let Some(s) = list
                    .current
                    .as_mut()
                    .filter(|s| weak.ptr_eq(&Arc::downgrade(&s.token)))
                else {
                    return;
                };
                if !d
                    .footnote_source()
                    .is_some_and(|(t, e)| s.matches(t, &e, cx))
                {
                    list.current = None;
                } else {
                    s.rows = rows;
                    if let Some(task) = s.pending.take() {
                        task.detach();
                    }
                    if let Some(enter) = s.enter.take() {
                        enter.dispatch(cx, move |d, input, action, w, cx| {
                            let valid = {
                                let panel = &d.footnote_list.borrow();
                                panel.input.as_ref() == Some(input)
                                    && panel
                                        .current
                                        .as_ref()
                                        .is_some_and(|s| weak.ptr_eq(&Arc::downgrade(&s.token)))
                            };
                            if valid {
                                d.first_footnote(input, action, w, cx);
                            }
                        });
                    }
                }
                cx.notify();
            });
        });
        let previous = list
            .current
            .take()
            .filter(|s| s.editor == editor.entity_id());
        list.current = Some(Snapshot {
            owner: t.e.entity_id(),
            editor: editor.entity_id(),
            path: t.n.path.clone(),
            text,
            token,
            enter: None,
            pending: Some(pending),
            _watch: cx.observe(&editor, |_, _, cx| cx.notify()),
            rows: Entries::default(),
            start: 0,
            cursor: Default::default(),
            limit: previous.as_ref().map_or(PAGE, |s| s.limit),
            expanded: None,
            scroll: previous.map_or_else(ScrollHandle::new, |s| s.scroll),
        });
    }
    fn footnote_action(
        &mut self,
        token: &Arc<()>,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((t, editor)) = self.footnote_source() else {
            return;
        };
        let id = t.e.entity_id();
        let text = {
            let mut list = self.footnote_list.borrow_mut();
            if list
                .input
                .as_ref()
                .is_some_and(|q| q.read(cx).is_composing())
                || editor.read(cx).is_composing()
            {
                return;
            }
            let Some(s) = list.current.as_mut().filter(|s| {
                Arc::ptr_eq(&s.token, token) && s.pending.is_none() && s.matches(t, &editor, cx)
            }) else {
                return;
            };
            if let Action::Page(i, to) = action {
                s.cursor.select(None);
                s.expanded = Some((i, to));
                cx.notify();
                return;
            }
            s.text.clone()
        };
        if self.jump_busy(cx)
            || self.picker.is_some()
            || self.rename.is_some()
            || self.deleting.is_some()
        {
            return;
        }
        let (row, range, edit) = match action {
            Action::Copy(range) => {
                let _ = self.copy_footnote_range(&text, range, cx);
                return;
            }
            Action::Duplicate(_, range) => return self.duplicate_range(id, text, range, w, cx),
            Action::Place(_, range, place) => {
                if let Err(message) = self.place_source_range(id, text, range, place, w, cx) {
                    self.status = message;
                    cx.notify();
                }
                return;
            }
            Action::Jump(row, range, edit) => (row, range, edit),
            Action::Page(..) => return,
        };
        if self.linked_editor(id).is_some() {
            self.reveal_link_range(id, range, w, cx);
        } else if let Some(h) = t.popout {
            if t.conflict.is_some() {
                self.status = "Проверьте конфликт исходной заметки".into();
                cx.notify();
            } else if edit {
                self.select_window_source(h, id, (row, range), cx);
            } else {
                self.select_window_at(h, id, Some((row, range)), cx);
            }
        } else if self.focus_sidebar_note(RightTab::Footnotes, id, w, cx)
            && ropes_are_instances(&text, editor.read(cx).text())
        {
            self.remember_jump(row, edit, cx);
            if self.preview() && !edit {
                self.jump_in_mode(row, w, cx);
            } else {
                self.edit_footnote(id, &text, range, w, cx);
            }
        }
    }
    fn first_footnote(
        &mut self,
        input: &Entity<InputState>,
        modifiers: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = input.read(cx).value().trim().to_lowercase();
        let hit = self.footnote_list.borrow().current.as_ref().and_then(|s| {
            Some((
                s.token.clone(),
                s.rows
                    .action(&query, &s.cursor, s.start, s.limit, modifiers)?,
            ))
        });
        if let Some((token, action)) = hit {
            self.footnote_action(&token, action, w, cx);
        }
    }
    pub(crate) fn footnote_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(input) = self.footnote_list.borrow().input.clone() else {
            return false;
        };
        if !input.read(cx).focus_handle(cx).is_focused(w) || self.footnote_source().is_none() {
            return false;
        }
        if input.read(cx).is_composing() {
            return true;
        }
        if let Some(direction) = link_cursor::direction(e, input.read(cx).value().is_empty()) {
            cx.stop_propagation();
            w.prevent_default();
            self.sync_footnotes(w, cx);
            let query = input.read(cx).value().trim().to_lowercase();
            if !cx.has_active_drag()
                && let Some(s) = self.footnote_list.borrow_mut().current.as_mut()
            {
                s.enter = None;
                if s.pending.is_none()
                    && let Some(step) = s.rows.step(
                        &query, &s.cursor, s.start, s.limit, s.expanded, &s.scroll, direction,
                    )
                {
                    s.apply_step(step);
                    cx.notify();
                }
            }
            return true;
        }
        match e.keystroke.key.as_str() {
            "escape" if !e.is_held => {
                if let Some(s) = self.footnote_list.borrow_mut().current.as_mut() {
                    if input.read(cx).value().is_empty() {
                        s.cursor.select(None);
                        s.enter = None;
                    } else {
                        s.reset_list();
                    }
                    cx.notify();
                }
                if input.read(cx).value().is_empty() {
                    self.focus_document(w, cx);
                } else {
                    input.update(cx, |q, cx| q.set_value("", w, cx));
                }
            }
            "enter" if !e.is_held => {
                self.sync_footnotes(w, cx);
                let action = e.keystroke.modifiers;
                let queued = {
                    if let Some(panel) = self
                        .footnote_list
                        .borrow_mut()
                        .current
                        .as_mut()
                        .filter(|s| s.pending.is_some())
                    {
                        panel.enter = Some(sidebar::Enter::new(&input, action, w, cx));
                        true
                    } else {
                        false
                    }
                };
                if !queued {
                    self.first_footnote(&input, action, w, cx);
                }
            }
            "enter" | "escape" => {}
            _ => return true,
        }
        cx.stop_propagation();
        w.prevent_default();
        true
    }
    pub(crate) fn footnote_view(&self, t: &Tab, cx: &Context<Self>) -> (Div, Div, ScrollHandle) {
        let lang = self.appearance.language;
        let list = self.footnote_list.borrow();
        let mut header = div().flex().flex_col().gap_1().px_2();
        let mut body = div().flex().flex_col().gap_2();
        let (Some(q), Some(s)) = (&list.input, &list.current) else {
            return (
                header,
                body.child(lang.text("Загрузка…", "Loading…")),
                ScrollHandle::new(),
            );
        };
        header = header.child(Input::new(q));
        if s.pending.is_some()
            || !self
                .footnote_source()
                .is_some_and(|(t, e)| s.matches(t, &e, cx))
        {
            return (
                header,
                body.child(lang.text("Обновление…", "Updating…")),
                s.scroll.clone(),
            );
        }
        let query = q.read(cx).value().trim().to_lowercase();
        let token = s.token.clone();
        let position = (s.start, s.limit, s.expanded);
        let filter = q.read(cx).value();
        let (rows, count) = self.render_footnotes(
            &s.rows,
            &s.cursor,
            &s.scroll,
            s.start,
            s.limit,
            s.expanded,
            &query,
            move |d, a, w, cx| {
                if d.mcp_dialog_open() || cx.has_active_drag() {
                    return;
                }
                {
                    let list = d.footnote_list.borrow();
                    if !list
                        .input
                        .as_ref()
                        .is_some_and(|q| q.read(cx).value() == filter)
                        || !list
                            .current
                            .as_ref()
                            .is_some_and(|s| (s.start, s.limit, s.expanded) == position)
                    {
                        return;
                    }
                }
                d.footnote_action(&token, a, w, cx);
            },
            cx,
        );
        let mut controls = div().flex().flex_wrap().gap_1();
        controls = if self.right_tab() == RightTab::Footnotes {
            controls.child(self.btn(
                156000,
                format!("{} · {count}   ×", lang.text("Сноски", "Footnotes")),
                Cmd::Footnotes,
                cx,
            ))
        } else {
            controls.child(
                div()
                    .text_xs()
                    .child(format!("{} · {count}", lang.text("Сноски", "Footnotes"))),
            )
        };
        controls = self.footnote_filters(controls, &s.rows, q, cx);
        if !self.special_view()
            && !self.preview()
            && t.conflict.is_none()
            && t.e.read(cx).is_editable()
            && self
                .tabs
                .get(self.active)
                .is_some_and(|active| active.e.entity_id() == s.owner)
        {
            for (key, label, inline) in [
                ("insert-note", lang.text("+ Сноска", "+ Footnote"), false),
                ("insert-inline", lang.text("+ Встроенная", "+ Inline"), true),
            ] {
                let token = s.token.clone();
                let hover = self.selected();
                controls = controls.child(
                    div()
                        .id(key)
                        .role(Role::Button)
                        .px_1()
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .child(label)
                        .on_click(cx.listener(move |d, _, w, cx| {
                            let Some((t, e)) = d.footnote_source() else {
                                return;
                            };
                            if d.special_view()
                                || d.preview()
                                || d.jump_busy(cx)
                                || d.picker.is_some()
                                || d.rename.is_some()
                                || d.deleting.is_some()
                                || !d
                                    .tabs
                                    .get(d.active)
                                    .is_some_and(|active| active.e.entity_id() == t.e.entity_id())
                                || !e.read(cx).is_editable()
                                || e.read(cx).is_composing()
                            {
                                return;
                            }
                            let valid = {
                                let list = d.footnote_list.borrow();
                                list.current.as_ref().is_some_and(|s| {
                                    Arc::ptr_eq(&token, &s.token) && s.matches(t, &e, cx)
                                }) && !list
                                    .input
                                    .as_ref()
                                    .is_some_and(|q| q.read(cx).is_composing())
                            };
                            if valid {
                                d.action(Cmd::InsertFootnote(inline), w, cx);
                            }
                        })),
                );
            }
        }
        if s.start > 0 {
            let token = s.token.clone();
            body = body.child(
                div()
                    .id("earlier-footnotes")
                    .role(Role::Button)
                    .py_1()
                    .cursor_pointer()
                    .text_color(self.accent())
                    .child(lang.text("← Ранее", "← Previous"))
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if let Some(s) = d
                            .footnote_list
                            .borrow_mut()
                            .current
                            .as_mut()
                            .filter(|s| Arc::ptr_eq(&s.token, &token))
                        {
                            s.apply_step(Step {
                                start: s.start.saturating_sub(s.limit),
                                expanded: None,
                                selected: None,
                            });
                            cx.notify();
                        }
                    })),
            );
        }
        body = body.children(rows);
        if count == 0 {
            body = body.child(if query.is_empty() {
                lang.text("В этой заметке нет сносок", "No footnotes in this note")
            } else {
                lang.text("Нет совпадений", "No matches")
            });
        } else if count > s.start + s.limit {
            let token = s.token.clone();
            body = body.child(
                div()
                    .id("more-footnotes")
                    .role(Role::Button)
                    .py_2()
                    .cursor_pointer()
                    .text_color(self.accent())
                    .child(lang.text("Показать ещё", "Show more"))
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if let Some(s) = d
                            .footnote_list
                            .borrow_mut()
                            .current
                            .as_mut()
                            .filter(|s| Arc::ptr_eq(&s.token, &token))
                        {
                            s.limit += PAGE;
                            cx.notify();
                        }
                    })),
            );
        }
        (header.child(controls), body, s.scroll.clone())
    }
}

impl Desk {
    pub(crate) fn main_footnotes_mcp(
        &mut self,
        session: &mut crate::mcp_session::references::Session,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use crate::mcp_session::references::{self as refs, Data, Effect, WAIT};
        if self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag() {
            return Err("Finish current operation first");
        }
        let (t, editor) = self.footnote_source().ok_or(WAIT)?;
        if editor.read(cx).is_composing() {
            return Err(WAIT);
        }
        let (token, action) = {
            let list = self.footnote_list.borrow();
            let s = list
                .current
                .as_ref()
                .filter(|s| s.pending.is_none() && s.matches(t, &editor, cx))
                .ok_or(WAIT)?;
            let p = refs::Panel {
                active: self.visible_note().map(|t| t.e.entity_id()),
                path: &s.path,
                source: &s.token,
                input: list.input.as_ref().ok_or(WAIT)?,
                scroll: &s.scroll,
                pinned: self.panel_path(RightTab::Footnotes).is_some(),
                start: s.start,
                limit: s.limit,
                paged: false,
                expanded: s.expanded,
                cursor: Some(&s.cursor),
                data: Data::Notes(&s.rows, &s.text),
            };
            (s.token.clone(), session.dispatch(p, self, name, a, w, cx)?)
        };
        match action {
            Effect::Done(reply) => {
                if name == "desktop_reference_control" && a["operation"] == "filter" {
                    self.footnote_list
                        .borrow_mut()
                        .current
                        .as_mut()
                        .ok_or(WAIT)?
                        .reset_list();
                }
                return Ok(reply);
            }
            Effect::Navigate(step) => self
                .footnote_list
                .borrow_mut()
                .current
                .as_mut()
                .ok_or(WAIT)?
                .apply_step(step),
            Effect::Note(Action::Copy(range)) => {
                let text = editor.read(cx).committed_text().clone();
                return self.copy_footnote_range(&text, range, cx);
            }
            Effect::Note(Action::Place(_, range, place)) => {
                let text = editor.read(cx).committed_text().clone();
                self.place_source_range(t.e.entity_id(), text, range, place, w, cx)
                    .map_err(|_| WAIT)?;
            }
            Effect::Note(action) => self.footnote_action(&token, action, w, cx),
            Effect::More => {
                self.footnote_list
                    .borrow_mut()
                    .current
                    .as_mut()
                    .ok_or(WAIT)?
                    .limit += PAGE
            }
            Effect::Pin(_) => self.toggle_panel_pin(RightTab::Footnotes),
            _ => return Err(WAIT),
        }
        cx.notify();
        Ok(refs::dispatched())
    }
}
