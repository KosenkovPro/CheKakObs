use super::*;
use crate::popout::linked::Linked;

use std::rc::Rc;

#[derive(Clone)]
pub(crate) enum Destination {
    Internal(yaml::PropertyLink),
    Below(yaml::PropertyLink),
    Web(String),
    Tag(String),
    Search(String),
    Edit(String, Op),
}

#[derive(Clone)]
pub(crate) struct Jump {
    owner: EntityId,
    editor: EntityId,
    path: String,
    revision: String,
    source: Rope,
    destination: Destination,
    modifiers: Modifiers,
}

impl Jump {
    pub(crate) fn new(
        tab: &Tab,
        editor: EntityId,
        source: Rope,
        destination: Destination,
        modifiers: Modifiers,
    ) -> Self {
        Self {
            owner: tab.e.entity_id(),
            editor,
            path: tab.n.path.clone(),
            revision: tab.n.rev.clone(),
            source,
            destination,
            modifiers,
        }
    }

    pub(crate) fn command(
        &self,
        d: &Desk,
        tab: &Tab,
        field: &Entity<EditorState>,
        cx: &App,
    ) -> Option<Cmd> {
        if self.owner != tab.e.entity_id()
            || self.editor != field.entity_id()
            || self.path != tab.n.path
            || tab.opening
            || tab.conflict.is_some()
            || d.jump_busy(cx)
            || d.mcp_dialog_open()
            || cx.has_active_drag()
            || field.read(cx).is_composing()
            || !ropes_are_instances(&self.source, field.read(cx).committed_text())
            || tab.n.rev != self.revision
        {
            return None;
        }
        match &self.destination {
            Destination::Below(link)
                if crate::navigation::LinkOpen::supports_split(link.kind)
                    && d.can_split_document(&link.path)
                    && d.v
                        .journal_link_current(&d.workspace.journal, &self.path, link) =>
            {
                Some(Cmd::property_below(self.path.clone(), link.clone()))
            }
            Destination::Internal(link)
                if d.v
                    .journal_link_current(&d.workspace.journal, &self.path, link) =>
            {
                Some(Cmd::property_link(
                    self.path.clone(),
                    link.clone(),
                    self.modifiers,
                ))
            }
            Destination::Web(url) if d.workspace.web => {
                Some(Cmd::Link(self.path.clone(), url.clone()))
            }
            Destination::Edit(key, op)
                if d.workspace.properties && tab.e.read(cx).is_editable() =>
            {
                if let Op::Convert(expected) = op {
                    let fields = d.sidebar.properties.inline_fields(&self.source);
                    let current = fields
                        .as_ref()
                        .as_ref()
                        .ok()?
                        .iter()
                        .find(|f| f.key == *key)?
                        .conversion_target(&d.workspace)?;
                    if current != *expected {
                        return None;
                    }
                }
                Some(Cmd::Property(
                    key.clone(),
                    *op,
                    self.path.clone(),
                    self.revision.clone(),
                ))
            }
            Destination::Search(query) if d.workspace.search_enabled => {
                Some(Cmd::SearchProperty(query.clone()))
            }
            Destination::Tag(tag) if d.workspace.search_enabled => {
                Some(Cmd::SearchTag(tag.clone(), self.modifiers.shift))
            }
            _ => None,
        }
    }

    // A drag can look valid but still yield a no-op (duplicate items) or
    // cross an unsupported YAML layout. Reject it before moving the writer.
    pub(crate) fn check_movement(&self) -> vault::Result<()> {
        if let Destination::Edit(key, op) = &self.destination
            && op.is_move()
        {
            yaml::change(&yaml_prefix(&self.source), *op, key, "")?;
        }
        Ok(())
    }

    // Promotion moves the writer, keeping its undo history. Its rope may be
    // distinct from the mirror's even when both hold the same document.
    pub(crate) fn writer_edit(&self, tab: &Tab, cx: &App) -> Option<(String, Op)> {
        let Destination::Edit(key, op) = &self.destination else {
            return None;
        };
        let state = tab.e.read(cx);
        if tab.e.entity_id() != self.owner
            || tab.n.path != self.path
            || tab.opening
            || tab.conflict.is_some()
            || !state.is_editable()
            || state.is_composing()
            || (tab.n.rev != self.revision && !tab.local_saves.connects(&self.revision, &tab.n.rev))
            || state.committed_text() != &self.source
        {
            return None;
        }
        Some((key.clone(), *op))
    }

    pub(crate) fn linked(&self, d: &Desk, link: &Linked, cx: &App) -> Option<Cmd> {
        let (_, editor) = d.linked_input(link, cx).ok()?;
        self.command(d, d.link_source(link.source)?, &editor, cx)
    }
}

type Follow = Rc<dyn Fn(&Jump, &mut Window, &mut App)>;

impl Desk {
    pub(crate) fn open_writer_property(
        &mut self,
        jump: &Jump,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.tabs.get(self.active) else {
            return false;
        };
        if self.special_view()
            || self.preview()
            || tab.popout.is_some()
            || self.selected_link(false).is_some()
        {
            return false;
        }
        let Some((key, op)) = jump.writer_edit(tab, cx) else {
            return false;
        };
        let result = if matches!(op, Op::Add(_)) {
            self.add_property(true, w, cx)
        } else {
            self.open_property(key, op, tab.n.path.clone(), tab.n.rev.clone(), w, cx)
        };
        if let Err(message) = result {
            self.status = message;
            cx.notify();
            return false;
        }
        self.picker
            .as_ref()
            .is_some_and(|p| matches!(p.mode, picker::Mode::Property(_)))
    }

    pub(crate) fn follow_mirror_property(
        &mut self,
        target: PaneTarget,
        jump: &Jump,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(link) = self.pane_link(target).cloned() else {
            return false;
        };
        let Some(cmd) = jump.linked(self, &link, cx) else {
            return false;
        };
        if matches!(cmd, Cmd::Property(..)) {
            if let Err(message) = jump.check_movement() {
                self.status = message;
                cx.notify();
                return false;
            }
            if !self.try_edit_main_link(target, w, cx) {
                return false;
            }
            return self.open_writer_property(jump, w, cx);
        }
        if target.focus(self, w, cx)
            && self
                .selected_link(false)
                .is_some_and(|l| Rc::ptr_eq(l, &link))
        {
            self.action(cmd, w, cx);
            return true;
        }
        false
    }

    // Build the rows from the mirror's own committed snapshot. A
    // writer may already have moved on by the time this view is prepainted.
    fn mirror_fields(&self, tab: &Tab, editor: EntityId, text: &Rope, follow: Follow) -> Div {
        let fields = self.sidebar.properties.inline_fields(text);
        let mut panel = div().flex().flex_col().gap_1();
        let fields = match fields.as_ref() {
            Err(message) => return panel.child(div().py_2().text_xs().child(message.clone())),
            Ok(fields) => fields,
        };
        let mut id = 0usize;
        let lang = self.appearance.language;
        let action = |button: Stateful<Div>, key: String, op: Op| {
            let jump = Jump::new(
                tab,
                editor,
                text.clone(),
                Destination::Edit(key, op),
                Modifiers::default(),
            );
            let follow = follow.clone();
            button.on_click(move |_, w, cx| {
                cx.stop_propagation();
                follow(&jump, w, cx);
            })
        };
        let control =
            |el: Div, id: usize, target: &reorder::Target<'_>, item: Option<usize>| -> AnyElement {
                let field = target.field;
                let query = self
                    .workspace
                    .search_enabled
                    .then(|| field.search_query(item))
                    .flatten();
                let edit = (!field.read_only).then(|| {
                    Destination::Edit(field.key.clone(), item.map_or(Op::Rename, Op::Value))
                });
                if query.is_none() && edit.is_none() {
                    return el.into_any_element();
                }
                let lang = self.appearance.language;
                let name = if edit.is_some() {
                    if item.is_some() {
                        lang.text("Изменить значение здесь", "Edit value here")
                    } else {
                        lang.text("Переименовать здесь", "Rename here")
                    }
                } else {
                    lang.text("Найти по свойству", "Search by property")
                };
                let value = item
                    .and_then(|i| field.values.get(i))
                    .map(|v| v.text.as_str());
                let mut label = format!("{name} · {}", field.key);
                if let Some(value) = value {
                    label.push_str(" · ");
                    label.push_str(&value[..value.floor_char_boundary(256)]);
                    if value.len() > 256 {
                        label.push('…');
                    }
                }
                let label = self.property_search_hint(label, &field.key, value);
                let hover = self.chrome_hover();
                let make = |destination| {
                    Jump::new(tab, editor, text.clone(), destination, Modifiers::default())
                };
                let edit = edit.map(make);
                let search = query.map(|q| make(Destination::Search(q)));
                let drag = edit.clone();
                let drop_action = follow.clone();
                let follow = follow.clone();
                let button = el
                    .id(("mirror-property-search", id))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .cursor_pointer()
                    .rounded_sm()
                    .hover(move |d| d.bg(hover))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                    })
                    .on_click(move |event, w, cx| {
                        cx.stop_propagation();
                        let modifiers = event.modifiers();
                        let chosen = if edit.is_none() || modifiers.control || modifiers.platform {
                            &search
                        } else {
                            &edit
                        };
                        if let Some(jump) = chosen {
                            follow(jump, w, cx);
                        }
                    });
                target
                    .bind_action(button, item, move |key, op, w, cx| {
                        let Some(mut jump) = drag.clone() else { return };
                        jump.destination = Destination::Edit(key, op);
                        let dispatch = drop_action.clone();
                        w.defer(cx, move |w, cx| dispatch(&jump, w, cx));
                    })
                    .into_any_element()
            };
        for (index, field) in fields.iter().enumerate() {
            let target = reorder::Target {
                owner: editor,
                snapshot: text,
                field,
                index,
                accent: self.accent(),
            };
            id += 1;
            let key = control(
                div().min_w_0().text_ellipsis().child(field.key.clone()),
                id,
                &target,
                None,
            );
            let multiple = field.list;
            let mut values = div().flex().flex_wrap().gap_1().min_w_0().flex_1();
            if field.read_only && field.values.is_empty() {
                values = values.child(div().opacity(0.6).child("—"));
            }
            for (index, value) in field.values.iter().enumerate() {
                id += 1;
                let label = if value.kind == Kind::Boolean {
                    div()
                        .flex_none()
                        .child(self.property_mark(value.text == "true"))
                } else {
                    let display = reading::metadata::display_value(value);
                    let label = if display.is_empty() {
                        self.appearance.language.text("Пусто", "Empty").to_owned()
                    } else {
                        display.into_owned()
                    };
                    div()
                        .min_w_0()
                        .max_w_full()
                        .text_ellipsis()
                        .when(multiple, |v| v.rounded_sm().px_1().bg(self.selected()))
                        .child(label)
                };
                let mut row = div()
                    .flex()
                    .min_w_0()
                    .max_w_full()
                    .items_center()
                    .child(control(label, id, &target, Some(index)));
                let button = |button: Stateful<Div>, destination: Destination| {
                    let follow = follow.clone();
                    let original =
                        Jump::new(tab, editor, text.clone(), destination, Modifiers::default());
                    button.on_click(move |event, w, cx| {
                        cx.stop_propagation();
                        let jump = Jump {
                            modifiers: event.modifiers(),
                            ..original.clone()
                        };
                        follow(&jump, w, cx);
                    })
                };
                if let Some((tag, icon)) = self.property_tag_button(id, &field.key, value) {
                    row = row.child(button(icon, Destination::Tag(tag)));
                }
                if let Some(link) = self.rendered_property_link(&tab.n.path, value) {
                    row = row.child(button(
                        self.property_link_control(id, &link, true),
                        Destination::Internal(link),
                    ));
                }
                if self.workspace.web
                    && let Some(url) = value.web_link()
                {
                    row = row.child(button(
                        self.property_web_button(id, &url),
                        Destination::Web(url),
                    ));
                }
                values = values.child(row);
            }
            if !field.read_only && (field.list || field.values.is_empty()) {
                let label = lang.text("Добавить значение", "Add value");
                values = values.child(action(
                    div()
                        .id(("mirror-append", index))
                        .role(Role::Button)
                        .aria_label(format!("{label} · {}", field.key))
                        .cursor_pointer()
                        .px_2()
                        .rounded_sm()
                        .hover(|d| d.underline())
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(label).build(w, cx)
                        })
                        .child(if field.values.is_empty() {
                            lang.text("+ Значение", "+ Value")
                        } else {
                            "+"
                        }),
                    field.key.clone(),
                    Op::Append,
                ));
            }
            let icon = match field.conversion_target(&self.workspace) {
                Some(kind) => action(
                    self.inline_type_button(field, index),
                    field.key.clone(),
                    Op::Convert(kind),
                )
                .into_any_element(),
                None => self.property_type_glyph(field, 14.).into_any_element(),
            };
            panel = panel.child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .py_1()
                    .child(
                        div()
                            .w(relative(0.35))
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(icon)
                            .child(key),
                    )
                    .child(values),
            );
        }
        let hover = self.chrome_hover();
        let label = lang.text("+ Добавить свойство", "+ Add property");
        panel.child(
            div().flex().child(action(
                div()
                    .id("mirror-add-property")
                    .role(Role::Button)
                    .aria_label(label)
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_xs()
                    .hover(move |d| d.bg(hover))
                    .child(label),
                String::new(),
                Op::Add(Format::Text),
            )),
        )
    }

    pub(crate) fn split_property_layer(
        &self,
        target: PaneTarget,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.live_in_pane(target)
            || self.workspace.live_property_display() != vault::PropertyDisplay::Visible
        {
            return None;
        }
        let (tab, pane) = self.split_note(target, cx).ok()?;
        if pane.state.reading || pane.live.1.property_rows.get() == 0 {
            return None;
        }
        self.live_views()
            .find(|v| v.target == target)?
            .property_form_rows(cx)?;
        let owner = cx.weak_entity();
        let fields = self.mirror_fields(
            tab,
            pane.mirror.entity_id(),
            pane.mirror.read(cx).committed_text(),
            Rc::new(move |jump, w, cx| {
                let _ = owner.update(cx, |d, cx| d.follow_split_property(target, jump, w, cx));
            }),
        );
        Some(Self::property_overlay(
            pane.mirror.clone(),
            &pane.live.1,
            fields,
        ))
    }

    fn follow_split_property(
        &mut self,
        target: PaneTarget,
        jump: &Jump,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok((tab, pane)) = self.split_note(target, cx) else {
            return;
        };
        if pane.state.reading
            || pane.live.1.property_rows.get() == 0
            || self.v.changed(&tab.n.path, &tab.n.rev)
        {
            return;
        }
        let Some(command) = jump.command(self, tab, &pane.mirror, cx) else {
            return;
        };
        if let Err(message) = jump.check_movement() {
            self.status = message;
            cx.notify();
            return;
        }
        if !target.focus(self, w, cx)
            || self.special_view()
            || self.preview()
            || self.graph.is_some()
            || self.selected_link(false).is_some()
        {
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if tab.e.entity_id() != jump.owner
            || tab.n.path != jump.path
            || tab.n.rev != jump.revision
            || tab.opening
            || tab.conflict.is_some()
            || tab.e.read(cx).is_composing()
            || tab.e.read(cx).committed_text() != &jump.source
            || self.v.changed(&tab.n.path, &tab.n.rev)
        {
            return;
        }
        if matches!(command, Cmd::Property(..)) {
            self.open_writer_property(jump, w, cx);
        } else {
            self.action(command, w, cx);
        }
    }

    pub(crate) fn mirror_property_layer(
        link: std::rc::Weak<Linked>,
        desk: WeakEntity<Desk>,
        follow: impl Fn(&Jump, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        canvas(
            move |bounds, w, cx| {
                let view = link.upgrade()?;
                let editor = view.editor()?;
                let form = view.property_form(cx)?;
                let state = editor.read(cx);
                let heading = state.range_to_bounds(&(0..3))?;
                let origin = point(heading.left(), heading.bottom());
                let width = bounds.right() - origin.x - px(16.);
                let rows = form.media.property_rows.get();
                let height = heading.size.height * rows as f32;
                if width < px(60.)
                    || heading.top() >= bounds.bottom()
                    || origin.y + height <= bounds.top()
                {
                    return None;
                }
                let desk = desk.upgrade()?;
                let owner = desk.read(cx);
                let label = owner
                    .appearance
                    .language
                    .text("Свойства заметки", "Note properties");
                let tab = owner.link_source(view.source)?;
                let fields = (rows > 0).then(|| {
                    owner.mirror_fields(
                        tab,
                        editor.entity_id(),
                        state.committed_text(),
                        Rc::new(follow),
                    )
                });
                let size = size(
                    heading.size.width.max(px(20.)).min(width),
                    heading.size.height,
                );
                let mut toggle = div()
                    .id(("mirror-properties", editor.entity_id()))
                    .aria_label(label)
                    .occlude()
                    .cursor_pointer()
                    .w(size.width)
                    .h(size.height)
                    .on_mouse_down(MouseButton::Left, |_, w, cx| {
                        w.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, w, cx| {
                        let Some(view) = link.upgrade() else { return };
                        let Some(editor) = view.editor() else { return };
                        let Some(form) = view.property_form(cx) else {
                            return;
                        };
                        form.set_open(&editor, form.media.property_rows.get() == 0, cx);
                        w.refresh();
                        cx.stop_propagation();
                    })
                    .into_any_element();
                toggle.layout_as_root(size.map(AvailableSpace::Definite), w, cx);
                toggle.prepaint_at(heading.origin, w, cx);
                let panel = fields.map(|fields| {
                    Self::property_box(
                        &editor,
                        fields,
                        form.media.property_scroll.clone(),
                        origin,
                        width,
                        height,
                        w,
                        cx,
                    )
                });
                Some((toggle, panel))
            },
            |_, elements, w, cx| {
                if let Some((mut toggle, panel)) = elements {
                    toggle.paint(w, cx);
                    if let Some(mut panel) = panel {
                        panel.paint(w, cx);
                    }
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}
