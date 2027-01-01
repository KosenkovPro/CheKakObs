use super::*;
use crate::sidebar::link_cursor::{self, Cursor, Step};
use rows::Event;
const PAGE: usize = 100;
type Fields = std::rc::Rc<vault::Result<Vec<yaml::Field>>>;

#[derive(Default)]
pub(crate) struct Panel {
    pub(crate) input: Option<Entity<InputState>>,
    current: Option<Snapshot>,
    pub(crate) list_source: Option<std::rc::Rc<crate::popout::fields::Snapshot>>,
    pub(super) property_links: std::cell::RefCell<super::inline::PropertyLinks>,
    inline: std::cell::RefCell<Option<(Rope, Fields)>>,
}
impl Panel {
    pub(super) fn inline_fields(&self, text: &Rope) -> Fields {
        if let Some(s) = &self.current
            && ropes_are_instances(&s.text, text)
            && let Some(data) = &s.fields
            && !data
                .as_ref()
                .as_ref()
                .is_ok_and(|fields| fields.iter().any(|f| f.read_only))
        {
            return data.clone();
        }
        let mut cached = self.inline.borrow_mut();
        if let Some((before, data)) = &*cached
            && ropes_are_instances(before, text)
        {
            return data.clone();
        }
        let fields = std::rc::Rc::new(parse_fields(text));
        *cached = Some((text.clone(), fields.clone()));
        fields
    }
}
struct Snapshot {
    owner: EntityId,
    editor: EntityId,
    path: String,
    revision: String,
    text: Rope,
    token: Arc<()>,
    fields: Option<Fields>,
    enter: Option<sidebar::Enter<crate::search_panel::SearchOpen>>,
    pending: Option<Task<()>>,
    _watch: Subscription,
    start: usize,
    cursor: Cursor,
    limit: usize,
    expanded: Option<(usize, usize)>,
    scroll: ScrollHandle,
}
impl Snapshot {
    fn reset_list(&mut self) {
        self.enter = None;
        self.limit = PAGE;
        self.start = 0;
        self.expanded = None;
        self.cursor.select(None);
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

    fn matches(&self, t: &Tab, e: &Entity<EditorState>, cx: &App) -> bool {
        t.e.entity_id() == self.owner
            && e.entity_id() == self.editor
            && t.n.path == self.path
            && t.property_snapshot(&self.revision, &self.text, e.read(cx).committed_text())
    }
}
impl Desk {
    fn property_source(&self) -> Option<(&Tab, Entity<EditorState>)> {
        if !self.workspace.properties
            || self.sidebar.catalog.active
            || !self.sidebar_visible()
            || !self.inspector_shows(RightTab::Properties)
        {
            return None;
        }
        let t = self
            .panel_note(RightTab::Properties)
            .filter(|t| !t.opening)?;
        let editor = if let Some(link) = self
            .selected_link(false)
            .filter(|l| l.source == t.e.entity_id())
        {
            link.editor()?
        } else {
            t.e.clone()
        };
        Some((t, editor))
    }
    pub(crate) fn sync_properties(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let keep = self.active_live()
            && self.workspace.properties
            && self.tabs.get(self.active).is_some_and(|t| {
                t.live.1.property_rows.get() > 0
                    && self
                        .sidebar
                        .properties
                        .inline
                        .borrow()
                        .as_ref()
                        .is_some_and(|(text, _)| {
                            ropes_are_instances(text, t.e.read(cx).committed_text())
                        })
            });
        if !keep {
            self.sidebar.properties.inline.get_mut().take();
        }
        if self.sync_property_catalog(w, cx) {
            self.sidebar.properties.current = None;
            return;
        }
        let Some((t, editor)) = self.property_source() else {
            self.sidebar.properties.current = None;
            return;
        };
        if self
            .sidebar
            .properties
            .current
            .as_ref()
            .is_some_and(|s| s.matches(t, &editor, cx))
        {
            return;
        }
        let owner = t.e.entity_id();
        let path = t.n.path.clone();
        let revision = t.n.rev.clone();
        let text = editor.read(cx).committed_text().clone();
        let panel = &mut self.sidebar.properties;
        if panel.input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(
                        self.appearance
                            .language
                            .text("Найти свойство или значение", "Find property or value"),
                    )
                    .default_value(self.sidebar.saved.properties.clone())
            });
            cx.subscribe(
                &input,
                |d, q, ev: &gpui_component::input::InputEvent, cx| {
                    let p = &mut d.sidebar.properties;
                    if p.input.as_ref() == Some(&q)
                        && matches!(ev, gpui_component::input::InputEvent::Change)
                    {
                        if let Some(s) = &mut p.current {
                            s.reset_list();
                        }
                        cx.notify();
                    }
                },
            )
            .detach();
            panel.input = Some(input);
        }
        let previous = panel
            .current
            .take()
            .filter(|s| s.editor == editor.entity_id());
        let token = Arc::new(());
        let weak = Arc::downgrade(&token);
        let source = text.clone();
        let pending = cx.spawn(async move |this, cx| {
            if source.len() > 16384 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(90))
                    .await;
            }
            if weak.strong_count() == 0 {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move { yaml::preview_fields(&yaml_prefix(&source)) })
                .await;
            let _ = this.update(cx, |d, cx| {
                let Some(s) = d
                    .sidebar
                    .properties
                    .current
                    .as_mut()
                    .filter(|s| weak.ptr_eq(&Arc::downgrade(&s.token)))
                else {
                    return;
                };
                s.fields = Some(std::rc::Rc::new(result));
                if let Some(task) = s.pending.take() {
                    task.detach();
                }
                if let Some(enter) = s.enter.take() {
                    enter.dispatch(cx, move |d, input, action, w, cx| {
                        let valid = {
                            let panel = &d.sidebar.properties;
                            panel.input.as_ref() == Some(input)
                                && panel
                                    .current
                                    .as_ref()
                                    .is_some_and(|s| weak.ptr_eq(&Arc::downgrade(&s.token)))
                        };
                        if valid {
                            d.first_property(input, action, w, cx);
                        }
                    });
                }
                cx.notify();
            });
        });
        panel.current = Some(Snapshot {
            owner,
            editor: editor.entity_id(),
            path,
            revision,
            text,
            token,
            fields: None,
            enter: None,
            pending: Some(pending),
            _watch: cx.observe(&editor, |_, _, cx| cx.notify()),
            start: 0,
            cursor: Default::default(),
            limit: previous.as_ref().map_or(PAGE, |s| s.limit),
            expanded: None,
            scroll: previous.map_or_else(ScrollHandle::new, |s| s.scroll),
        });
    }
    fn panel_property_event(
        &mut self,
        token: &Arc<()>,
        event: Event,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.is_some()
            || self.jump_busy(cx)
            || self.rename.is_some()
            || self.deleting.is_some()
        {
            return;
        }
        if self.sidebar.catalog.active {
            return;
        }
        let Some((t, editor)) = self.property_source() else {
            return;
        };
        let panel = &self.sidebar.properties;
        let Some(s) = panel.current.as_ref().filter(|s| {
            Arc::ptr_eq(&s.token, token) && s.fields.is_some() && s.matches(t, &editor, cx)
        }) else {
            return;
        };
        if panel
            .input
            .as_ref()
            .is_some_and(|q| q.read(cx).is_composing())
            || editor.read(cx).is_composing()
        {
            return;
        }
        let owner = s.owner;
        let text = s.text.clone();
        let revision = s.revision.clone();
        let path = s.path.clone();
        match event {
            Event::Navigate(route) => {
                if t.conflict.is_some() || !route.available(self, &path) {
                    return;
                }
                match route {
                    rows::Navigation::Tag {
                        name,
                        toggle,
                        exact,
                    } => self.select_panel_tag(&name, toggle, exact, w, cx),
                    rows::Navigation::Web(url) => self.action(Cmd::Link(path, url), w, cx),
                    rows::Navigation::Below(link) => {
                        self.action(Cmd::property_below(path, link), w, cx)
                    }
                    rows::Navigation::Link(link, modifiers) => {
                        self.action(Cmd::property_link(path, link, modifiers), w, cx)
                    }
                    rows::Navigation::Query(query) => self.search_property_query(query, w, cx),
                }
            }
            Event::Inspect(request) => {
                let intent = s
                    .fields
                    .as_deref()
                    .and_then(|fs| fs.as_ref().ok())
                    .and_then(|fs| request.resolve(fs));
                let _ = self.inspect_panel_property(intent, None, w, cx);
            }
            Event::Page(i, to) => {
                let s = self.sidebar.properties.current.as_mut().unwrap();
                s.cursor.select(None);
                s.expanded = Some((i, to));
                cx.notify();
            }
            Event::Edit(key, op, check) => {
                if editor.entity_id() != owner
                    || !editor.read(cx).is_editable()
                    || t.conflict.is_some()
                {
                    return;
                }
                if !self.focus_sidebar_note(RightTab::Properties, owner, w, cx) {
                    return;
                }
                if !self.tabs.get(self.active).is_some_and(|tab| {
                    tab.e.entity_id() == owner
                        && tab.n.path == path
                        && tab.property_snapshot(&revision, &text, tab.e.read(cx).text())
                }) {
                    self.status = "Заметка изменилась. Выберите свойство ещё раз".into();
                    cx.notify();
                    return;
                }
                if matches!(op, Op::Add(_)) {
                    self.action(Cmd::AddPanelProperty(owner), w, cx);
                } else {
                    let revision = self.tabs[self.active].n.rev.clone();
                    let cmd = match (op, check) {
                        (Op::Value(item), Some(on)) => {
                            Cmd::CheckProperty(key, item, on, path, revision)
                        }
                        _ => Cmd::Property(key, op, path, revision),
                    };
                    self.action(cmd, w, cx);
                }
            }
            Event::Source(row, opening) => {
                use crate::search_panel::SearchOpen;
                let at = text.line_to_byte_idx(row, ropey::LineType::LF);
                if let SearchOpen::Place(place) = opening {
                    if let Err(message) = self.place_source_range(owner, text, at..at, place, w, cx)
                    {
                        self.status = message;
                        cx.notify();
                    }
                } else if opening == SearchOpen::Duplicate {
                    self.duplicate_range(owner, text, at..at, w, cx);
                } else if editor.entity_id() != owner {
                    self.reveal_link_range(owner, at..at, w, cx);
                } else if let Some(h) = t.popout {
                    self.select_window_source(h, owner, (row as u32, at..at), cx);
                } else if self.focus_sidebar_note(RightTab::Properties, owner, w, cx)
                    && ropes_are_instances(&text, editor.read(cx).text())
                {
                    self.remember_jump(row as u32, true, cx);
                    self.action(Cmd::Jump(row as u32), w, cx);
                }
            }
        }
    }
    fn first_property(
        &mut self,
        q: &Entity<InputState>,
        opening: crate::search_panel::SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = q.read(cx).value().trim().to_lowercase();
        if let Some(s) = &self.sidebar.properties.current
            && let Some(Ok(fields)) = s.fields.as_deref()
            && let Some(event) = rows::selected(
                fields,
                &query,
                &s.cursor,
                s.start,
                s.limit,
                opening,
                self.property_source().is_some_and(|(t, e)| {
                    s.owner == s.editor && t.conflict.is_none() && e.read(cx).is_editable()
                }),
            )
        {
            let token = s.token.clone();

            self.panel_property_event(&token, event, w, cx);
        }
    }
    pub(crate) fn property_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.catalog_key(e, w, cx) {
            return true;
        }
        let Some(q) = self
            .sidebar
            .properties
            .input
            .clone()
            .filter(|q| q.read(cx).focus_handle(cx).is_focused(w))
        else {
            return false;
        };
        if self.property_source().is_none() {
            return false;
        }
        if q.read(cx).is_composing() {
            return true;
        }
        if let Some(dir) = link_cursor::direction(e, q.read(cx).value().is_empty()) {
            w.prevent_default();
            cx.stop_propagation();
            self.sync_properties(w, cx);
            let query = q.read(cx).value().trim().to_lowercase();
            if !cx.has_active_drag()
                && let Some(s) = self.sidebar.properties.current.as_mut()
            {
                s.enter = None;
                if let Some(Ok(fields)) = s.fields.as_deref()
                    && let Some(step) = rows::step(
                        fields, &query, &s.cursor, s.start, s.limit, s.expanded, &s.scroll, dir,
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
                if let Some(s) = self.sidebar.properties.current.as_mut() {
                    if q.read(cx).value().is_empty() {
                        s.cursor.select(None);
                        s.enter = None;
                    } else {
                        s.reset_list();
                    }
                    cx.notify();
                }
                if q.read(cx).value().is_empty() {
                    self.focus_document(w, cx);
                } else {
                    q.update(cx, |v, cx| v.set_value("", w, cx));
                }
            }
            "enter" if !e.is_held => {
                self.sync_properties(w, cx);
                let action = crate::sidebar::link_menu::source_open(e.keystroke.modifiers);
                let queued = {
                    if let Some(panel) = self
                        .sidebar
                        .properties
                        .current
                        .as_mut()
                        .filter(|s| s.pending.is_some())
                    {
                        panel.enter = Some(sidebar::Enter::new(&q, action, w, cx));
                        true
                    } else {
                        false
                    }
                };
                if !queued {
                    self.first_property(&q, action, w, cx);
                }
            }
            "enter" | "escape" => {}
            _ => return true,
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }
    pub(crate) fn properties_view(&self, t: &Tab, cx: &Context<Self>) -> (Div, Div, ScrollHandle) {
        let lang = self.appearance.language;
        let panel = &self.sidebar.properties;
        let mut header = div().flex().flex_col().gap_1().px_2();
        let mut body = div().flex().flex_col().gap_1();
        let (Some(q), Some(s)) = (&panel.input, &panel.current) else {
            return (
                header,
                body.child(lang.text("Загрузка…", "Loading…")),
                ScrollHandle::new(),
            );
        };
        header = header.child(Input::new(q));
        let Some(fields) = s.fields.as_ref().filter(|_| {
            self.property_source()
                .is_some_and(|(t, e)| s.matches(t, &e, cx))
        }) else {
            return (
                header,
                body.child(lang.text("Обновление…", "Updating…")),
                s.scroll.clone(),
            );
        };
        let writable = s.owner == s.editor
            && t.conflict.is_none()
            && t.e.read(cx).is_editable()
            && !t.e.read(cx).is_composing();
        let query = q.read(cx).value().trim().to_lowercase();
        let token = s.token.clone();
        let position = (s.start, s.limit, s.expanded);
        let filter = q.read(cx).value();
        let (controls, rows, total) = self.render_properties(
            fields,
            &s.path,
            writable.then_some((s.owner, &s.text)),
            true,
            &s.cursor,
            &s.scroll,
            s.start,
            &query,
            s.limit,
            s.expanded,
            move |d, event, w, cx| {
                let panel = &d.sidebar.properties;
                if d.mcp_dialog_open()
                    || !panel
                        .input
                        .as_ref()
                        .is_some_and(|q| q.read(cx).value() == filter)
                    || !panel
                        .current
                        .as_ref()
                        .is_some_and(|s| (s.start, s.limit, s.expanded) == position)
                {
                    return;
                }
                d.panel_property_event(&token, event, w, cx);
            },
            cx,
        );
        if s.start > 0 {
            let token = s.token.clone();
            body = body.child(
                div()
                    .id("earlier-properties")
                    .role(Role::Button)
                    .py_1()
                    .cursor_pointer()
                    .text_color(self.accent())
                    .child(lang.text("← Ранее", "← Previous"))
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if let Some(s) = d
                            .sidebar
                            .properties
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
        if total == 0 {
            body = body.child(if query.is_empty() {
                lang.text("В этой заметке нет свойств", "No properties in this note")
            } else {
                lang.text("Нет совпадений", "No matches")
            });
        } else if total > s.start + s.limit {
            let token = s.token.clone();
            body = body.child(
                div()
                    .id("more-properties")
                    .role(Role::Button)
                    .py_2()
                    .cursor_pointer()
                    .text_color(self.accent())
                    .child(lang.text("Показать ещё", "Show more"))
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if let Some(s) = d
                            .sidebar
                            .properties
                            .current
                            .as_mut()
                            .filter(|s| Arc::ptr_eq(&token, &s.token))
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
    pub(crate) fn main_properties_mcp(
        &mut self,
        session: &mut crate::mcp_session::references::Session,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use crate::mcp_session::references::{self as refs, Data, Effect, WAIT};
        if self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag() {
            return Err(WAIT);
        }
        let (t, e) = self.property_source().ok_or(WAIT)?;
        let p = &self.sidebar.properties;
        let s = p
            .current
            .as_ref()
            .filter(|s| s.matches(t, &e, cx) && !e.read(cx).is_composing())
            .ok_or(WAIT)?;
        let input = p.input.as_ref().ok_or(WAIT)?;
        let fields = s
            .fields
            .as_deref()
            .ok_or(WAIT)?
            .as_ref()
            .map_err(|_| "Cannot display YAML properties")?;
        let ids = rows::indices(fields, &input.read(cx).value().trim().to_lowercase());
        let writable = s.owner == s.editor
            && t.conflict.is_none()
            && e.read(cx).is_editable()
            && !fields.iter().any(|f| f.read_only);
        let token = s.token.clone();
        let panel = refs::Panel {
            active: self.visible_note().map(|t| t.e.entity_id()),
            path: &s.path,
            source: &s.token,
            input,
            scroll: &s.scroll,
            pinned: self.panel_path(RightTab::Properties).is_some(),
            start: s.start,
            limit: s.limit,
            paged: false,
            expanded: s.expanded,
            cursor: Some(&s.cursor),
            data: Data::Properties(fields, &ids, writable),
        };
        let effect = session.dispatch(panel, self, name, a, w, cx)?;
        if matches!(effect, Effect::Property(Event::Navigate(_))) && t.conflict.is_some() {
            return Err("Resolve the property source conflict before navigating");
        }
        if let Effect::Property(Event::Source(row, crate::search_panel::SearchOpen::Place(place))) =
            effect
        {
            if self.sidebar.catalog.active || t.conflict.is_some() {
                return Err(WAIT);
            }
            let at = s.text.line_to_byte_idx(row, ropey::LineType::LF);
            self.place_source_range(s.owner, s.text.clone(), at..at, place, w, cx)
                .map_err(|_| WAIT)?;
            cx.notify();
            return Ok(refs::dispatched());
        }
        if let Effect::Property(Event::Inspect(request)) = effect {
            let intent = request.resolve(fields);
            return self.inspect_panel_property(intent, None, w, cx);
        }
        let s = self.sidebar.properties.current.as_mut().ok_or(WAIT)?;
        match effect {
            Effect::Done(reply) => {
                if name == "desktop_reference_control" && a["operation"] == "filter" {
                    s.reset_list();
                }
                return Ok(reply);
            }
            Effect::Navigate(step) => s.apply_step(step),
            Effect::More => s.limit += PAGE,
            Effect::Property(event) => self.panel_property_event(&token, event, w, cx),
            Effect::Pin(_) => self.toggle_panel_pin(RightTab::Properties),
            _ => return Err(WAIT),
        }
        cx.notify();
        Ok(refs::dispatched())
    }
}
