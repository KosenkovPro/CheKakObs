use super::*;
use vault::properties::{self as yaml, Action as Op, Format, Kind};

use gpui_component::RopeExt;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;
mod catalog;
mod inline;
mod list_draft;
pub(crate) use list_draft::{DraftAction, ListDraft};
pub(crate) mod completion;
pub(crate) use catalog::CatalogPanel;
pub(crate) mod form_mcp;
pub(crate) mod mirror;
mod panel;
pub(crate) mod reorder;
pub(crate) mod rows;
pub(crate) use panel::Panel;
// The YAML parser only consumes the opening block. Preserve offsets and
// avoid flattening the Markdown body when a note is large.
pub(crate) fn yaml_prefix(text: &Rope) -> String {
    bounded_yaml_prefix(text, usize::MAX).unwrap_or_default()
}

pub(crate) fn bounded_yaml_prefix(text: &Rope, max_bytes: usize) -> Option<String> {
    let first: String = text.chars().take(5).collect();
    if !matches!(first.as_str(), "---" | "---\r")
        && !first.starts_with("---\n")
        && !first.starts_with("---\r\n")
    {
        return None;
    }
    let mut prefix = String::new();
    let mut line = 0;
    for ch in text.chars() {
        if prefix.len() + ch.len_utf8() > max_bytes {
            return None;
        }
        prefix.push(ch);
        if ch == '\n' {
            if line > 0 && matches!(&prefix[line..], "---\n" | "...\n" | "---\r\n" | "...\r\n") {
                break;
            }
            line = prefix.len();
        }
    }
    Some(prefix)
}
pub(crate) fn parse_fields(text: &Rope) -> vault::Result<Vec<yaml::Field>> {
    yaml::panel_fields(&yaml_prefix(text))
}

// Copy the input verbatim, without formatting it as YAML or touching the note.
pub(crate) fn copy_field_input(
    input: &Entity<InputState>,
    label: &'static str,
) -> impl IntoElement {
    let input = input.clone();
    div()
        .id(label)
        .role(Role::Button)
        .cursor_pointer()
        .px_2()
        .py_1()
        .rounded_md()
        .text_xs()
        .child(label)
        .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
        .on_click(move |_, _, cx| {
            let state = input.read(cx);
            if !state.is_composing() && !state.value().is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(state.value().to_string()));
            }
        })
}

impl Tab {
    // Only property views may follow local writes. The exact editor buffer,
    // owner and path still have to match, even for an identical revision.
    pub(crate) fn property_snapshot(&self, revision: &str, before: &Rope, now: &Rope) -> bool {
        ropes_are_instances(before, now)
            && (self.n.rev == revision || self.local_saves.connects(revision, &self.n.rev))
    }
}

impl Edit {
    fn current(&self, tab: &Tab, cx: &App) -> bool {
        tab.e.entity_id() == self.owner
            && tab.popout == self.window
            && tab.reading == self.reading
            && tab.n.path == self.path
            && tab.conflict.is_none()
            && tab.property_snapshot(&self.revision, &self.snapshot, tab.e.read(cx).text())
    }
}

pub(super) fn list_chip(
    value: impl IntoElement,
    key: &str,
    index: usize,
    color: Rgba,
    remove: Stateful<Div>,
    lang: vault::UiLanguage,
) -> Div {
    div()
        .flex()
        .items_center()
        .max_w_full()
        .min_w_0()
        .rounded_md()
        .bg(color)
        .child(value)
        .child(
            remove
                .flex_none()
                .role(Role::Button)
                .aria_label(format!(
                    "{} {} {} «{}»",
                    lang.text("Удалить элемент", "Delete item"),
                    index + 1,
                    lang.text("из списка", "from list"),
                    key
                ))
                .px_1()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(rgba(0xe2717933)))
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(
                        lang.text("Удалить элемент…", "Delete item…"),
                    )
                    .build(w, cx)
                })
                .child("×"),
        )
}

impl Edit {
    fn prepare_removal(&mut self, removal: Op, lang: vault::UiLanguage) -> vault::Result<()> {
        if self.removal != Some(removal) {
            return Err("Удаление недоступно".into());
        }
        let prefix = yaml_prefix(&self.snapshot);
        let (span, token) = yaml::change(&prefix, removal, &self.key, "")?;
        self.preview = Some(preview_yaml(&prefix, span, &token));
        self.heading = if let Op::RemoveItem(i) = removal {
            format!(
                "{} {} {} «{}»?",
                lang.text("Удалить элемент", "Delete item"),
                i + 1,
                lang.text("из списка", "from list"),
                self.key
            )
        } else {
            format!(
                "{} «{}» {}",
                lang.text("Удалить свойство", "Delete property"),
                self.key,
                lang.text("со всеми значениями?", "and all its values?")
            )
        };
        self.confirm = true;
        self.inline = false;
        Ok(())
    }
}

pub(super) fn removal_action(op: Op, list: bool) -> Option<Op> {
    match op {
        Op::Rename => Some(Op::Delete),
        Op::Value(i) if list => Some(Op::RemoveItem(i)),
        _ => None,
    }
}

pub(super) fn removal_label(op: Op, lang: vault::UiLanguage) -> &'static str {
    if op == Op::Delete {
        lang.text("Удалить свойство…", "Delete property…")
    } else {
        lang.text("Удалить элемент…", "Delete item…")
    }
}

pub(super) struct Edit {
    completion: completion::Completion,
    _names: Option<Arc<()>>,
    draft: ListDraft,
    existing: std::collections::HashSet<String>,
    owner: EntityId,
    window: Option<AnyWindowHandle>,
    reading: bool,
    snapshot: Rope,
    pub heading: String,
    pub value: String,
    key: String,
    pub op: Op,
    initial_op: Op,
    manual_type: bool,
    pub extra: Option<Entity<InputState>>,
    pub confirm: bool,
    removal: Option<Op>,
    preview: Option<(String, String)>,
    inline: bool,
    boolean: bool,
    datetime: bool,
    path: String,
    revision: String,
    month: Option<String>,
}

pub(super) const TYPES: [(Format, &str); 6] = [
    (Format::Text, "Текст"),
    (Format::Number, "Число"),
    (Format::Date, "Дата"),
    (Format::Boolean, "Флажок"),
    (Format::List, "Список"),
    (Format::DateTime, "Дата и время"),
];

pub(crate) fn property_icon(key: &str, kind: Option<Format>) -> Icon {
    if vault::tags::tag_key(key) {
        return Icon::Tag;
    }
    match kind {
        Some(Format::Text) => Icon::PropertyText,
        Some(Format::Number) => Icon::PropertyNumber,
        Some(Format::Boolean) => Icon::PropertyBoolean,
        Some(Format::List) => Icon::PropertyList,
        Some(Format::Date) => Icon::Calendar,
        Some(Format::DateTime) => Icon::Clock,
        None => Icon::Settings,
    }
}

pub(crate) fn type_label(kind: Format, lang: vault::UiLanguage) -> &'static str {
    let english = match kind {
        Format::Text => "Text",
        Format::Number => "Number",
        Format::Date => "Date",
        Format::Boolean => "Checkbox",
        Format::List => "List",
        Format::DateTime => "Date & time",
    };
    let russian = TYPES
        .iter()
        .find(|(k, _)| *k == kind)
        .expect("known format")
        .1;
    lang.text(russian, english)
}

impl Edit {
    pub(super) fn suggest_type(&mut self, kind: Option<Format>, cx: &App) {
        if let Op::Add(old) = self.op
            && !self.manual_type
        {
            let kind = kind.unwrap_or(Format::Text);
            if old != kind {
                self.set_add_type(kind, cx);
            }
        }
    }

    fn set_add_type(&mut self, kind: Format, cx: &App) {
        self.op = Op::Add(kind);
        self.boolean = kind == Format::Boolean;
        self.datetime = kind == Format::DateTime;
        self.month = if kind == Format::Date || self.datetime {
            self.extra
                .as_ref()
                .map(|e| e.read(cx).value().split('T').next().unwrap().to_string())
                .filter(|s| yaml::month(s, 0).is_some())
                .or_else(|| vault::Journal::default().clock_text(false).ok())
        } else {
            None
        };
    }
}

pub(super) fn preview_yaml(
    src: &str,
    span: std::ops::Range<usize>,
    token: &str,
) -> (String, String) {
    let start = src[..span.start].rfind('\n').map_or(0, |i| i + 1);
    let end = if src[..span.end].ends_with('\n') {
        span.end
    } else {
        src[span.end..]
            .find('\n')
            .map_or(src.len(), |i| i + span.end)
    };
    (
        src[start..end].to_owned(),
        format!(
            "{}{}{}",
            &src[start..span.start],
            token,
            &src[span.end..end]
        ),
    )
}

impl Desk {
    pub(crate) fn cancel_property_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.picker
            && let picker::Mode::Property(edit) = &p.mode
            && !p.input.read(cx).is_composing()
            && !edit
                .extra
                .as_ref()
                .is_some_and(|q| q.read(cx).is_composing())
        {
            self.dismiss_picker(w, cx);
        }
    }

    pub(crate) fn pending_property(&self, cx: &App) -> Option<EntityId> {
        let p = self.picker.as_ref()?;
        let picker::Mode::Property(edit) = &p.mode else {
            return None;
        };
        let input = p.input.read(cx);
        let pending = input.is_composing()
            || input.value().as_ref() != edit.value
            || edit.extra.as_ref().is_some_and(|q| {
                let extra = q.read(cx);
                extra.is_composing() || !extra.value().is_empty()
            })
            || !edit.draft.items.is_empty()
            || edit.op != edit.initial_op;
        pending.then_some(edit.owner)
    }

    pub(crate) fn guard_property_input(&mut self, cx: &mut Context<Self>) -> bool {
        let pending = self.pending_property(cx).is_some();
        if pending && let Some(p) = self.picker.as_mut() {
            p.error = "Сохраните изменения свойства или отмените редактирование".into();
            cx.notify();
        }
        !pending
    }

    pub(super) fn inline_field(&self, cx: &App) -> Option<&picker::Picker> {
        let p = self.picker.as_ref()?;
        let picker::Mode::Property(edit) = &p.mode else {
            return None;
        };
        let t = self.tabs.get(self.active)?;
        (edit.inline
            && self.note_live(t)
            && self.workspace.live_property_display() == vault::PropertyDisplay::Visible
            && !self.preview()
            && !self.special_view()
            && self.empty_index().is_none()
            && self.graph.is_none()
            && edit.current(t, cx)
            && t.live.1.property_rows.get() > 0
            && t.e.read(cx).display_map().is_folded_at(0))
        .then_some(p)
    }

    fn edit_field(
        &mut self,
        cmd: Cmd,
        snapshot: &Rope,
        owner: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_field(cmd, snapshot, owner, false, w, cx)
    }

    fn activate_field(
        &mut self,
        cmd: Cmd,
        snapshot: &Rope,
        owner: EntityId,
        search: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        if !self.tabs.get(self.active).is_some_and(|t| {
            t.e.entity_id() == owner
                && t.popout.is_none()
                && ropes_are_instances(t.e.read(cx).text(), snapshot)
        }) || self.special_view()
            || self.preview()
        {
            return;
        }
        let Cmd::Property(key, op, path, revision) = cmd else {
            return;
        };
        let tab = &self.tabs[self.active];
        if tab.n.path != path || !tab.property_snapshot(&revision, snapshot, tab.e.read(cx).text())
        {
            return;
        }
        if search {
            if tab.opening
                || tab.conflict.is_some()
                || tab.e.read(cx).is_composing()
                || self.jump_busy(cx)
            {
                return;
            }
            let item = match op {
                Op::Rename => None,
                Op::Value(i) => Some(i),
                _ => return,
            };
            let query = self
                .sidebar
                .properties
                .inline_fields(snapshot)
                .as_ref()
                .as_ref()
                .ok()
                .and_then(|fields| fields.iter().find(|f| f.key == key)?.search_query(item));
            if let Some(query) = query {
                self.search_property_query(query, w, cx);
            }
            return;
        }
        let remove = matches!(op, Op::RemoveItem(_));
        let op = if let Op::RemoveItem(i) = op {
            Op::Value(i)
        } else {
            op
        };
        let inline = matches!(op, Op::Value(_) | Op::Append);
        self.action(Cmd::Property(key, op, path, tab.n.rev.clone()), w, cx);
        if !inline {
            return;
        }
        let Some(p) = &mut self.picker else { return };
        let picker::Mode::Property(edit) = &mut p.mode else {
            return;
        };
        if remove {
            self.delete_property(w, cx);
            return;
        }
        edit.inline = true;
        if edit.boolean {
            let value = if edit.value == "true" {
                "false"
            } else {
                "true"
            };
            self.choose_property_value(value, w, cx);
            self.apply_property(w, cx);
        } else {
            let len = edit.value.len();
            p.input.update(cx, |q, cx| q.set_selected_range(0..len, cx));
        }
        cx.notify();
    }

    fn field_input(&self, p: &picker::Picker, cx: &Context<Self>) -> Div {
        let input = p.input.clone();
        let accent = self.accent();
        let hover = self.selected();
        let controls = div()
            .id("inline-value")
            .flex()
            .w_full()
            .items_center()
            .gap_1()
            .child(div().min_w_0().flex_1().child(Input::new(&p.input)))
            .child(
                div()
                    .id("apply-value")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(accent)
                    .hover(move |d| d.bg(hover))
                    .child("✓")
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Сохранить · Enter").build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, w, cx| s.apply_property(w, cx))),
            )
            .child(
                div()
                    .id("cancel-value")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .child("×")
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Отменить · Esc").build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, w, cx| s.cancel_property_edit(w, cx))),
            )
            .child(
                div()
                    .id("expand-value")
                    .when(cfg!(all(test, windows)), |d| {
                        #[cfg(all(test, windows))]
                        let d = smoke::toolbar_point(d, 80111);
                        d
                    })
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .child("…")
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Открыть редактор свойства")
                            .build(w, cx)
                    })
                    .on_click(cx.listener(|s, _, w, cx| {
                        if let Some(p) = &mut s.picker
                            && let picker::Mode::Property(edit) = &mut p.mode
                        {
                            edit.inline = false;
                            p.input.update(cx, |q, cx| q.focus(w, cx));
                            cx.notify();
                        }
                    })),
            );
        #[cfg(all(test, windows))]
        let controls = smoke::toolbar_point(controls, 80109);
        div()
            .flex()
            .flex_col()
            .w_full()
            .on_mouse_down_out(cx.listener(move |s, _, w, cx| {
                if !s.picker.as_ref().is_some_and(|p| p.input == input) {
                    return;
                }
                if s.guard_property_input(cx) {
                    s.dismiss_picker(w, cx);
                } else {
                    w.prevent_default();
                    cx.stop_propagation();
                    if !input.read(cx).is_composing()
                        && let Some(p) = &mut s.picker
                        && let picker::Mode::Property(edit) = &mut p.mode
                    {
                        edit.inline = false;
                        input.update(cx, |q, cx| q.focus(w, cx));
                    }
                }
            }))
            .child(controls)
            .children(match &p.mode {
                picker::Mode::Property(edit) if !edit.confirm => {
                    edit.draft
                        .controls(self, edit.op, &p.input, cx, Self::stage_property)
                }
                _ => None,
            })
            .children(match &p.mode {
                picker::Mode::Property(edit) if !edit.confirm => {
                    edit.completion
                        .buttons(self, &p.input, cx, Self::choose_property_link)
                }
                _ => None,
            })
            .when(!p.error.is_empty(), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(rgb(0xdf647b))
                        .child(p.error.clone()),
                )
            })
    }

    pub(super) fn inline_properties(&self, t: &Tab, cx: &Context<Self>) -> impl IntoElement {
        Self::property_layer(t, self.inline_property_fields(t, cx))
    }

    pub(super) fn property_layer(t: &Tab, fields: Div) -> impl IntoElement {
        Self::property_overlay(t.e.clone(), &t.live.1, fields)
    }

    fn property_overlay(
        editor: Entity<EditorState>,
        media: &live_media::Media,
        fields: Div,
    ) -> AnyElement {
        let rows = media.property_rows.get();
        let scroll = media.property_scroll.clone();
        canvas(
            move |bounds, w, cx| {
                let state = editor.read(cx);
                if !state.display_map().is_folded_at(0) || state.is_composing() {
                    return None;
                }
                let heading = state.range_to_bounds(&(0..3))?;
                let origin = point(heading.left(), heading.bottom());
                let width = bounds.right() - origin.x - px(16.);
                let height = heading.size.height * rows as f32;
                if width < px(60.)
                    || origin.y >= bounds.bottom()
                    || origin.y + height <= bounds.top()
                {
                    return None;
                }
                let form =
                    Self::property_box(&editor, fields, scroll, origin, width, height, w, cx);
                Some(form)
            },
            |_, mut form, w, cx| {
                if let Some(form) = form.as_mut() {
                    form.paint(w, cx);
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn property_box(
        editor: &Entity<EditorState>,
        fields: Div,
        scroll: ScrollHandle,
        origin: Point<Pixels>,
        width: Pixels,
        height: Pixels,
        w: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let mut form = div()
            .id(("inline-properties", editor.entity_id()))
            .occlude()
            .w(width)
            .h(height)
            .relative()
            .child(
                div()
                    .id("property-list")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .text_sm()
                    .pr_3()
                    .py_1()
                    .child(fields),
            )
            .child(
                gpui_component::scroll::Scrollbar::vertical(&scroll)
                    .mode(gpui_component::scroll::ScrollbarMode::Always),
            )
            .into_any_element();
        form.layout_as_root(size(width, height).map(AvailableSpace::Definite), w, cx);
        form.prepaint_at(origin, w, cx);
        form
    }

    fn inline_property_fields(&self, t: &Tab, cx: &Context<Self>) -> Div {
        let owner = t.e.entity_id();
        let mut panel = div().flex().flex_col().gap_1();
        let snapshot = t.e.read(cx).committed_text();
        let cached = self.sidebar.properties.inline_fields(snapshot);
        let fields = match cached.as_ref() {
            Err(e) => return panel.child(div().py_2().text_xs().child(e.clone())),
            Ok(fields) => fields,
        };
        let mut id = 0usize;
        for (index, field) in fields.iter().enumerate() {
            let target = reorder::Target {
                owner,
                snapshot,
                field,
                index,
                accent: self.accent(),
            };
            let path = t.n.path.clone();
            let revision = t.n.rev.clone();
            let drop_field = move |s: &mut Self,
                                   key: String,
                                   op: Op,
                                   source: &Rope,
                                   w: &mut Window,
                                   cx: &mut Context<Self>| {
                s.edit_field(
                    Cmd::Property(key, op, path.clone(), revision.clone()),
                    source,
                    owner,
                    w,
                    cx,
                )
            };
            let command =
                |op| Cmd::Property(field.key.clone(), op, t.n.path.clone(), t.n.rev.clone());
            let editing = self.inline_field(cx).and_then(|p| match &p.mode {
                picker::Mode::Property(edit) if edit.key == field.key => Some((p, edit.op)),
                _ => None,
            });
            let change_type = field.conversion_target(&self.workspace).map(|kind| {
                let src = snapshot.clone();
                let cmd = command(Op::Convert(kind));
                self.inline_type_button(field, index).on_click(
                    cx.listener(move |s, _, w, cx| s.edit_field(cmd.clone(), &src, owner, w, cx)),
                )
            });
            let src = snapshot.clone();
            let rename = command(Op::Rename);
            let append = command(Op::Append);
            let mut values = div().flex().flex_wrap().gap_1();
            let empty = field.values.is_empty();
            for (i, v) in field.values.iter().enumerate() {
                id += 1;
                if let Some((p, Op::Value(index))) = editing
                    && i == index
                {
                    values = values.child(self.field_input(p, cx));
                    continue;
                }
                let src = snapshot.clone();
                let cmd = command(Op::Value(i));
                let color = self.selected();
                let link = self.rendered_property_link(&t.n.path, v);
                let web = if self.workspace.web {
                    v.web_destination()
                } else {
                    None
                };
                let tag = self
                    .property_tag_button(id, &field.key, v)
                    .map(|(name, button)| {
                        let path = t.n.path.clone();
                        let revision = t.n.rev.clone();
                        let source = snapshot.clone();
                        button.on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                            cx.stop_propagation();
                            if s.picker.is_none()
                                && !s.special_view()
                                && !s.preview()
                                && !s.jump_busy(cx)
                                && s.tabs.get(s.active).is_some_and(|tab| {
                                    tab.e.entity_id() == owner
                                        && tab.n.path == path
                                        && tab.conflict.is_none()
                                        && !tab.opening
                                        && !tab.e.read(cx).is_composing()
                                        && tab.property_snapshot(
                                            &revision,
                                            &source,
                                            tab.e.read(cx).text(),
                                        )
                                })
                            {
                                s.action(
                                    Cmd::SearchTag(name.clone(), event.modifiers().shift),
                                    w,
                                    cx,
                                );
                            }
                        }))
                    });
                let value = self
                    .inline_value_button(id, &field.key, v, link.as_ref(), web.as_ref(), tag)
                    .when_some(web, |button, (url, _)| {
                        let open = self.property_web_button(id, &url);
                        let path = t.n.path.clone();
                        let revision = t.n.rev.clone();
                        let source = snapshot.clone();
                        button.child(open.on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            if s.workspace.web
                                && s.picker.is_none()
                                && !s.special_view()
                                && !s.preview()
                                && !s.jump_busy(cx)
                                && s.tabs.get(s.active).is_some_and(|tab| {
                                    tab.e.entity_id() == owner
                                        && tab.n.path == path
                                        && tab.conflict.is_none()
                                        && !tab.opening
                                        && !tab.e.read(cx).is_composing()
                                        && tab.property_snapshot(
                                            &revision,
                                            &source,
                                            tab.e.read(cx).text(),
                                        )
                                })
                            {
                                s.action(Cmd::Link(path.clone(), url.clone()), w, cx);
                            }
                        })))
                    })
                    .when_some(link, |button, link| {
                        let path = t.n.path.clone();
                        let revision = t.n.rev.clone();
                        let source = snapshot.clone();
                        button.child(
                            self.property_link_control(
                                id,
                                &link,
                                v.kind == vault::properties::Kind::DateTime,
                            )
                            .on_click(cx.listener(
                                move |s, event: &ClickEvent, w, cx| {
                                    cx.stop_propagation();
                                    if s.picker.is_none()
                                        && !s.special_view()
                                        && !s.preview()
                                        && !s.jump_busy(cx)
                                        && s.tabs.get(s.active).is_some_and(|tab| {
                                            tab.e.entity_id() == owner
                                                && tab.n.path == path
                                                && tab.conflict.is_none()
                                                && !tab.opening
                                                && tab.property_snapshot(
                                                    &revision,
                                                    &source,
                                                    tab.e.read(cx).text(),
                                                )
                                        })
                                        && s.v.journal_link_current(
                                            &s.workspace.journal,
                                            &path,
                                            &link,
                                        )
                                    {
                                        s.action(
                                            Cmd::property_link(
                                                path.clone(),
                                                link.clone(),
                                                event.modifiers(),
                                            ),
                                            w,
                                            cx,
                                        );
                                    }
                                },
                            )),
                        )
                    })
                    .when(cfg!(all(test, windows)), |d| {
                        #[cfg(all(test, windows))]
                        let d = if id == 1 {
                            smoke::toolbar_point(d, 80108)
                        } else if id == 2 {
                            smoke::toolbar_point(d, 80110)
                        } else {
                            d
                        };
                        d
                    })
                    .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                        let m = e.modifiers();
                        s.activate_field(cmd.clone(), &src, owner, m.control || m.platform, w, cx)
                    }));
                if field.list && !field.read_only {
                    let source = snapshot.clone();
                    let remove = command(Op::RemoveItem(i));
                    let button = div().id(("remove-prop-item", id)).on_click(cx.listener(
                        move |s, _, w, cx| {
                            cx.stop_propagation();
                            s.edit_field(remove.clone(), &source, owner, w, cx)
                        },
                    ));
                    let value = target.bind(value, Some(i), cx, drop_field.clone());
                    values = values.child(list_chip(
                        value,
                        &field.key,
                        i,
                        color,
                        button,
                        self.appearance.language,
                    ));
                } else {
                    values = values.child(value);
                }
            }
            if let Some((p, Op::Append)) = editing {
                values = values.child(self.field_input(p, cx));
            } else if field.list || empty {
                let src = snapshot.clone();
                values = values.child(
                    div()
                        .id(("append-property", index))
                        .when(cfg!(all(test, windows)), |d| {
                            #[cfg(all(test, windows))]
                            let d = smoke::toolbar_point(d, 80112);
                            d
                        })
                        .px_2()
                        .py_1()
                        .cursor_pointer()
                        .rounded_md()
                        .hover(|d| d.underline())
                        .child(if empty {
                            self.appearance.language.text("+ Значение", "+ Value")
                        } else {
                            "+"
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.edit_field(append.clone(), &src, owner, w, cx)
                        })),
                );
            }
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(change_type)
                    .child(
                        target.bind(
                            div()
                                .id(("property-name", index))
                                .role(Role::Button)
                                .aria_label(format!(
                                    "{} «{}»",
                                    self.appearance
                                        .language
                                        .text("Переименовать свойство", "Rename property"),
                                    field.key
                                ))
                                .tooltip({
                                    let key = self.property_search_hint(
                                        field.key.clone(),
                                        &field.key,
                                        None,
                                    );
                                    move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(key.clone())
                                            .build(w, cx)
                                    }
                                })
                                .cursor_pointer()
                                .hover(|d| d.underline())
                                .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                    let m = e.modifiers();
                                    s.activate_field(
                                        rename.clone(),
                                        &src,
                                        owner,
                                        m.control || m.platform,
                                        w,
                                        cx,
                                    )
                                }))
                                .w(relative(0.28))
                                .truncate()
                                .text_xs()
                                .child(field.key.clone()),
                            None,
                            cx,
                            drop_field,
                        ),
                    )
                    .child(values.flex_1().min_w_0()),
            );
        }
        panel.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .text_xs()
                .child(self.btn(
                    80106,
                    "+ Добавить свойство".into(),
                    Cmd::AddInlineProperty,
                    cx,
                ))
                .child(self.btn(80107, "YAML".into(), Cmd::Jump(0), cx)),
        )
    }

    pub(super) fn add_property(
        &mut self,
        inline: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.workspace.properties || !self.finish_periodic(cx) {
            return Ok(());
        }
        self.leave_graph();
        let tab = self.tabs.get(self.active).ok_or("Откройте заметку")?;
        let fields = parse_fields(tab.e.read(cx).committed_text())?;
        let lang = self.appearance.language;
        let extra = cx.new(|cx| InputState::new(w, cx).placeholder(lang.text("Значение", "Value")));
        cx.subscribe(
            &extra,
            |s, q, ev: &gpui_component::input::InputEvent, cx| {
                if matches!(ev, gpui_component::input::InputEvent::Change)
                    && let Some(p) = &mut s.picker
                    && let picker::Mode::Property(edit) = &p.mode
                    && edit.extra.as_ref() == Some(&q)
                {
                    p.error.clear();
                    cx.notify();
                }
            },
        )
        .detach();
        if tab.opening
            || tab.conflict.is_some()
            || !tab.e.read(cx).is_editable()
            || tab.e.read(cx).is_composing()
        {
            return Err("Проверьте доступность редактора".into());
        }
        let edit = Edit {
            reading: tab.reading,
            completion: Default::default(),
            draft: Default::default(),
            _names: Some(self.sidebar.catalog.keep_names()),
            existing: fields.into_iter().map(|f| f.key.to_lowercase()).collect(),
            owner: tab.e.entity_id(),
            window: tab.popout,
            snapshot: tab.e.read(cx).committed_text().clone(),
            heading: self
                .appearance
                .language
                .text("Добавить свойство", "Add property")
                .into(),
            key: String::new(),
            value: String::new(),
            op: Op::Add(Format::Text),
            manual_type: false,
            initial_op: Op::Add(Format::Text),
            confirm: false,
            removal: None,
            preview: None,
            extra: Some(extra),
            inline: false,
            boolean: false,
            datetime: false,
            path: tab.n.path.clone(),
            revision: tab.n.rev.clone(),
            month: None,
        };
        if !inline {
            self.right = true;
            self.history = None;
        }
        self.start_picker(picker::Mode::Property(Box::new(edit)), w, cx);
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn check_reading_property(
        &mut self,
        key: String,
        item: usize,
        checked: bool,
        path: String,
        rev: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        if let Err(e) = self.open_property(
            key,
            vault::properties::Action::Value(item),
            path,
            rev,
            w,
            cx,
        ) {
            self.status = e;
        } else if let Some(p) = &self.picker
            && let picker::Mode::Property(edit) = &p.mode
            && edit.boolean
            && edit.value == checked.to_string()
        {
            self.choose_property_value(if checked { "false" } else { "true" }, w, cx);
            self.apply_property(w, cx);
        }
    }

    pub(super) fn open_property(
        &mut self,
        key: String,
        op: Op,
        path: String,
        revision: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.workspace.properties {
            return Ok(());
        }
        let tab = self.tabs.get(self.active).ok_or("Откройте заметку")?;
        if tab.n.rev != revision || tab.n.path != path {
            return Err("Заметка изменилась. Выберите свойство ещё раз".into());
        }
        let snapshot = tab.e.read(cx).committed_text().clone();
        if !self.finish_periodic(cx) {
            return Err(self.status.clone());
        }
        let tab = self.tabs.get(self.active).ok_or("Откройте заметку")?;
        if tab.n.path != path || !tab.property_snapshot(&revision, &snapshot, tab.e.read(cx).text())
        {
            return Err("Заметка изменилась. Выберите свойство ещё раз".into());
        }
        let revision = tab.n.rev.clone();
        let fields = parse_fields(tab.e.read(cx).committed_text())?;
        if yaml::values_only(&fields)
            && !fields
                .iter()
                .any(|f| f.key == key && f.allows_nested_edit(op))
        {
            return Err("Для изменения структуры вложенных свойств откройте YAML".into());
        }
        let field = fields
            .iter()
            .find(|f| f.key == key)
            .ok_or("Свойство не найдено")?;
        let lang = self.appearance.language;
        let (op, removal) = match op {
            Op::Delete if !field.read_only => (Op::Rename, Some(op)),
            Op::RemoveItem(i) if field.list && !field.read_only => (Op::Value(i), Some(op)),
            _ => (op, None),
        };
        let (heading, initial, month) = match op {
            Op::MoveItem { .. } | Op::MoveProperty(_) => (
                reorder::title(op, &key, lang).ok_or("Недоступное действие")?,
                String::new(),
                None,
            ),
            Op::Convert(_) => (
                format!(
                    "{} «{key}»",
                    lang.text("Изменить тип свойства", "Change property type for")
                ),
                String::new(),
                None,
            ),
            Op::Rename => (
                format!(
                    "{} «{key}»",
                    lang.text("Переименовать свойство", "Rename property")
                ),
                key.clone(),
                None,
            ),
            Op::Append => (
                format!("{key} · {}", lang.text("Добавить значение", "Add value")),
                String::new(),
                None,
            ),
            Op::Value(index) => {
                let value = field.values.get(index).ok_or("Значение не найдено")?;
                let kind = match value.kind {
                    Kind::Text => lang.text("Текст", "Text"),
                    Kind::Number => lang.text("Число", "Number"),
                    Kind::Boolean => "true / false",
                    Kind::DateTime => lang.text(
                        "Дата и время · ГГГГ-ММ-ДДTчч:мм",
                        "Date & time · YYYY-MM-DDThh:mm",
                    ),
                    Kind::Date => lang.text("Дата · ГГГГ-ММ-ДД", "Date · YYYY-MM-DD"),
                };
                (
                    format!("{key}   ·   {kind}"),
                    value.text.clone(),
                    matches!(value.kind, Kind::Date | Kind::DateTime)
                        .then(|| value.text.split('T').next().unwrap().to_owned()),
                )
            }
            _ => return Err("Выберите свойство".into()),
        };
        if tab.opening
            || tab.conflict.is_some()
            || !tab.e.read(cx).is_editable()
            || tab.e.read(cx).is_composing()
        {
            return Err("Проверьте доступность редактора".into());
        }
        let mut conversion_error = None;
        let mut edit = Edit {
            reading: tab.reading,
            owner: tab.e.entity_id(),
            window: tab.popout,
            snapshot: tab.e.read(cx).committed_text().clone(),
            heading,
            completion: Default::default(),
            draft: ListDraft {
                append: field.list,
                ..Default::default()
            },
            _names: field
                .suggests_values(op)
                .then(|| self.sidebar.catalog.keep_names()),
            existing: Default::default(),
            inline: false,
            datetime: matches!(op,Op::Value(i) if field.values[i].kind==Kind::DateTime),
            boolean: matches!(op,Op::Value(i) if field.values[i].kind==Kind::Boolean),
            key,
            op,
            manual_type: false,
            initial_op: op,
            extra: None,
            confirm: false,
            removal: if op == Op::Rename && !yaml::can_delete_field(&fields, &field.key) {
                None
            } else {
                removal_action(op, field.list)
            },
            preview: if op.is_move() {
                let prefix = yaml_prefix(&snapshot);
                let (span, token) = yaml::change(&prefix, op, &field.key, "")?;
                Some(preview_yaml(&prefix, span, &token))
            } else if let Op::Convert(kind) = op
                && field.format() != Some(kind)
            {
                let prefix = yaml_prefix(&snapshot);
                match yaml::change(&prefix, op, &field.key, "") {
                    Ok((span, token)) => Some(preview_yaml(&prefix, span, &token)),
                    Err(error) => {
                        conversion_error = Some(error);
                        None
                    }
                }
            } else {
                None
            },
            path,
            revision,
            value: initial,
            month,
        };
        if let Some(action) = removal {
            edit.prepare_removal(action, lang)?;
        }
        self.start_picker(picker::Mode::Property(Box::new(edit)), w, cx);
        if let Some(error) = conversion_error
            && let Some(p) = &mut self.picker
        {
            p.error = error;
        }
        Ok(())
    }

    fn patch_property(
        &mut self,
        deleting: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.finish_periodic(cx) {
            return Err(self.status.clone());
        }
        let p = self.picker.as_ref().ok_or("Закрыто")?;
        let picker::Mode::Property(edit) = &p.mode else {
            return Err("Выберите свойство".into());
        };
        let tab = self.tabs.get(self.active).ok_or("Откройте заметку")?;
        let editor = tab.e.read(cx);
        if !self.workspace.properties
            || !edit.current(tab, cx)
            || self.v.changed(&edit.path, &tab.n.rev)
            || tab.opening
            || !editor.is_editable()
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.deleting.is_some()
            || self.rename.is_some()
        {
            return Err("Заметка изменилась. Закройте окно и проверьте новую версию".into());
        }
        if editor.is_composing()
            || p.input.read(cx).is_composing()
            || edit
                .extra
                .as_ref()
                .is_some_and(|q| q.read(cx).is_composing())
        {
            return Err("Завершите ввод".into());
        }
        let text = editor.value();
        let dirty = text.as_ref() != tab.n.text;
        let input = p.input.read(cx).value();
        let (span, token) = if deleting && edit.confirm {
            yaml::change(
                &text,
                edit.removal.ok_or("Удаление недоступно")?,
                &edit.key,
                "",
            )?
        } else if deleting || edit.confirm {
            return Err("Для удаления нажмите кнопку подтверждения".into());
        } else if let Some(extra) = &edit.extra {
            edit.draft
                .patch(&text, edit.op, &input, &extra.read(cx).value())?
        } else {
            edit.draft.patch(&text, edit.op, &edit.key, &input)?
        };
        if (deleting || edit.op.is_move() || matches!(edit.op, Op::Convert(_)))
            && edit.preview.as_ref() != Some(&preview_yaml(&text, span.clone(), &token))
        {
            return Err("Проверьте результат изменения ещё раз".into());
        }
        let changed = text[span.clone()] != token;
        let e = tab.e.clone();
        let detached = tab.popout;
        if changed {
            self.in_note_window(tab, w, cx, |w, cx| {
                replace_property_token(&tab.e, span, token, w, cx)
            })?;
            let reading = detached.is_none() && self.preview();
            let saved = self.persist_property(e.entity_id(), dirty, w, cx);
            if reading && self.preview() && self.tabs.get(self.active).is_some_and(|t| t.e == e) {
                self.reload_page(cx);
            }
            saved?;
            if reading && self.tabs.get(self.active).is_some_and(|t| t.e == e) {
                self.reader_property =
                    Some((e.entity_id(), e.read(cx).editor_history().0, false, dirty));
            }
        }
        self.dismiss_picker(w, cx);
        if changed {
            if let Some(h) = detached {
                self.select_window(h, e.entity_id(), cx);
            } else {
                self.focus_document(w, cx);
            }
        }
        Ok(())
    }

    // A reader has no focused text input. Only replay the exact form edit
    // advertised by the status bar, never an unrelated editor transaction.
    pub(crate) fn reader_property_step(&self, cx: &App) -> Option<bool> {
        let (id, revision, redo, _) = self.reader_property?;
        let t = self.tabs.get(self.active)?;
        let (current, back, forward) = t.e.read(cx).editor_history();
        (t.reading
            && t.popout.is_none()
            && !self.special_view()
            && self.graph.is_none()
            && t.e.entity_id() == id
            && current == revision
            && (if redo { forward } else { back }) > 0
            && self.paired_step(t, !redo, cx).is_none())
        .then_some(redo)
    }

    pub(crate) fn replay_reader_property(
        &mut self,
        redo: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let stale = "Свойство изменилось. Проверьте заметку";
        let (id, revision, _, dirty) = self.reader_property.ok_or(stale)?;
        let t = self.tabs.get(self.active).ok_or(stale)?;
        if self.reader_property_step(cx) != Some(redo)
            || !self.split_edit_available(t, cx)
            || cx.has_active_drag()
            || self.v.changed(&t.n.path, &t.n.rev)
            || !t
                .e
                .update(cx, |e, cx| e.replay_editor_step(revision, !redo, w, cx))
        {
            return Err(stale.into());
        }
        let current = t.e.read(cx).editor_history().0;
        self.reader_property = None;
        let result = self.persist_property(id, dirty, w, cx);
        self.reload_page(cx);
        result?;
        self.reader_property = Some((id, current, !redo, dirty));
        if !redo {
            self.status = crate::hotkeys::display_chord(self.appearance.language.text(
                "Изменение свойства отменено · Ctrl+Y для повтора",
                "Property change undone · Ctrl+Y to redo",
            ));
        }
        Ok(())
    }

    pub(crate) fn persist_property(
        &mut self,
        id: EntityId,
        dirty: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        // The form already settled any worker owning this editor. Other
        // editors, including outstanding background writes, stay untouched.
        let skip: Vec<_> = self
            .tabs
            .iter()
            .map(|t| t.e.entity_id())
            .filter(|&other| other != id)
            .collect();
        self.status = crate::hotkeys::display_chord(self.appearance.language.text(
            "Свойство изменено · Ctrl+Z для отмены",
            "Property changed · Ctrl+Z to undo",
        ));
        let saved = if dirty {
            self.checkpoint_except(&skip, cx)
        } else {
            self.sync_except(&skip, w, cx)
        };
        cx.notify();
        if saved {
            Ok(())
        } else {
            Err(format!(
                "Правка осталась в редакторе. Не удалось сохранить · {}",
                self.status
            ))
        }
    }

    pub(super) fn apply_property(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.patch_property(false, w, cx)
            && let Some(p) = &mut self.picker
        {
            p.error = e;
        }
        cx.notify();
    }
    pub(super) fn delete_property(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.guard_property_input(cx) {
            return;
        }
        if let Some(p) = &mut self.picker
            && let picker::Mode::Property(edit) = &mut p.mode
            && let Some(removal) = edit.removal
        {
            if !edit.confirm {
                p.error = edit
                    .prepare_removal(removal, self.appearance.language)
                    .err()
                    .unwrap_or_default();
            } else if let Err(e) = self.patch_property(true, w, cx)
                && let Some(p) = &mut self.picker
            {
                p.error = e;
            }
            cx.notify();
        }
    }

    pub(crate) fn property_options(
        &self,
        name: &str,
        existing: &std::collections::HashSet<String>,
    ) -> Vec<(String, Format)> {
        let query = name.to_lowercase();
        let configured = &self.workspace.property_types;
        let standard = ["tags", "aliases", "cssclasses"]
            .into_iter()
            .filter(|key| {
                key.starts_with(&query) && *key != query && !configured.contains_key(*key)
            })
            .map(|key| (key.to_owned(), Format::List));
        let keys = self
            .sidebar
            .catalog
            .names(&self.v)
            .map_or(&[][..], |c| c.keys.as_slice());
        let first = keys.partition_point(|k| k.folded < query);
        let discovered = keys[first..]
            .iter()
            .take_while(|k| k.folded.starts_with(&query))
            .filter(|k| {
                k.folded != query
                    && !existing.contains(&k.folded)
                    && !configured.contains_key(&k.folded)
                    && !matches!(k.folded.as_str(), "tags" | "aliases" | "cssclasses")
            })
            .filter_map(|k| {
                let kind = self
                    .workspace
                    .new_property_type(&k.name)
                    .or_else(|| k.suggested_format())?;
                Some((k.name.clone(), kind))
            });
        configured
            .range(query.clone()..)
            .take_while(|(k, _)| k.starts_with(&query))
            .filter(|(k, _)| *k != &query)
            .map(|(_, entry)| entry.clone())
            .chain(standard)
            .chain(discovered)
            .filter(|(name, _)| !existing.contains(&name.to_lowercase()))
            .take(5)
            .collect()
    }
    pub(crate) fn property_suggestions<T: 'static>(
        &self,
        existing: &std::collections::HashSet<String>,
        completion: &completion::Completion,
        input: &Entity<InputState>,
        cx: &Context<T>,
        choose: fn(&mut T, String, &mut Window, &mut Context<T>),
    ) -> Option<Div> {
        if input.read(cx).is_composing() {
            return None;
        }
        let selected = completion.selected_name(input, cx);
        let names = self.property_options(&input.read(cx).value(), existing);
        let lang = self.appearance.language;
        let message = match self.sidebar.catalog.name_coverage(&self.v) {
            None => Some(
                lang.text("Поиск свойств…", "Finding properties…")
                    .to_owned(),
            ),
            Some(Err(())) => Some(
                lang.text("Каталог свойств недоступен", "Property catalog unavailable")
                    .to_owned(),
            ),
            Some(Ok(0)) => None,
            Some(Ok(count)) => Some(format!(
                "{} · {count}",
                lang.text("Пропущено файлов", "Files skipped")
            )),
        };
        if names.is_empty() && message.is_none() {
            return None;
        }
        let mut options = div().flex().flex_wrap().gap_1().text_xs();
        for (i, (name, kind)) in names.into_iter().enumerate() {
            let input = input.clone();
            let prefix = input.read(cx).value();
            options = options.child(
                div()
                    .id(("suggest-property", i))
                    .role(Role::Button)
                    .cursor_pointer()
                    .px_1()
                    .rounded_sm()
                    .bg(self.selected())
                    .when(selected.as_ref() == Some(&name), |el| {
                        el.text_color(self.accent())
                            .border_1()
                            .border_color(self.accent())
                    })
                    .max_w_full()
                    .truncate()
                    .child(format!(
                        "{name} · {}",
                        type_label(kind, self.appearance.language)
                    ))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if !input.read(cx).is_composing() && input.read(cx).value() == prefix {
                            choose(s, name.clone(), w, cx);
                        }
                    })),
            );
        }
        if let Some(message) = message {
            options = options.child(div().text_color(self.muted_text()).child(message));
        }
        Some(options)
    }

    fn set_property_name(&mut self, name: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.picker else { return };
        let picker::Mode::Property(edit) = &mut p.mode else {
            return;
        };
        if !matches!(edit.op, Op::Add(_) | Op::Rename)
            || edit.confirm
            || p.input.read(cx).is_composing()
        {
            return;
        }
        edit.completion.highlight_name(&p.input, None, cx);
        let kind = self
            .sidebar
            .catalog
            .new_type(&self.v, &self.workspace, &name);
        p.input.update(cx, |v, cx| v.replace_all(name, w, cx));
        edit.suggest_type(kind, cx);
        p.error.clear();
        cx.notify();
    }

    pub(super) fn property_form(
        &self,
        edit: &Edit,
        query: &str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let lang = self.appearance.language;
        let bg = self.selected();
        let extra_text = edit.extra.as_ref().map(|q| q.read(cx).value());
        let current = extra_text.as_ref().map_or(query, |text| text.as_ref());
        let mut tools = div().flex().flex_wrap().items_center().gap_1();
        if let Some(p) = &self.picker
            && !edit.confirm
        {
            match edit.op {
                Op::Add(_) | Op::Rename => {
                    tools = tools.child(copy_field_input(
                        &p.input,
                        lang.text("Копировать имя", "Copy name"),
                    ))
                }
                Op::Value(_) | Op::Append => {
                    tools = tools.child(copy_field_input(
                        &p.input,
                        lang.text("Копировать значение", "Copy value"),
                    ))
                }
                _ => {}
            }
            if let Some(extra) = &edit.extra {
                tools = tools.child(copy_field_input(
                    extra,
                    lang.text("Копировать значение", "Copy value"),
                ));
            }
        }
        tools = tools
            .children(edit.draft.copy_button(lang))
            .children(edit.draft.pending_button(lang));
        tools = tools.child(
            div()
                .id("cancel-property-form")
                .role(Role::Button)
                .cursor_pointer()
                .px_2()
                .py_1()
                .text_xs()
                .child(lang.text("Отменить", "Cancel"))
                .on_click(cx.listener(|s, _, w, cx| s.cancel_property_edit(w, cx))),
        );
        let mut form = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().truncate().text_xs().child(edit.path.clone()))
            .child(tools);
        if !self
            .tabs
            .get(self.active)
            .is_some_and(|t| edit.current(t, cx))
            || !self.workspace.properties
        {
            if let Some(extra) = &edit.extra {
                form = form.child(Input::new(extra));
            }
            return form.child(div().text_sm().child(lang.text(
                "Источник изменился или недоступен. Скопируйте ввод перед отменой.",
                "Source changed or unavailable. Copy your input before cancelling.",
            )));
        }
        if matches!(edit.op, Op::Add(_))
            && let Some(p) = &self.picker
        {
            form = form.children(self.property_suggestions(
                &edit.existing,
                &edit.completion,
                &p.input,
                cx,
                Self::set_property_name,
            ));
        }
        let converting = matches!(edit.op, Op::Convert(_));
        if edit.extra.is_some() || converting {
            let mut types = div().flex().flex_wrap().gap_1();
            for (i, (kind, _)) in TYPES.into_iter().enumerate() {
                if !edit.draft.items.is_empty() && kind != Format::List {
                    continue;
                }
                let label = type_label(kind, lang);
                types = types.child(
                    div()
                        .id(("prop-type", i))
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .when(
                            edit.op == Op::Add(kind) || edit.op == Op::Convert(kind),
                            |d| d.bg(bg),
                        )
                        .hover(move |d| d.bg(bg))
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = &mut s.picker
                                && let picker::Mode::Property(edit) = &mut p.mode
                            {
                                if matches!(edit.op, Op::Convert(_)) {
                                    edit.op = Op::Convert(kind);
                                    edit.preview = None;
                                    p.error.clear();
                                    if let Some(_tab) =
                                        s.tabs.get(s.active).filter(|t| edit.current(t, cx))
                                    {
                                        let prefix = yaml_prefix(&edit.snapshot);
                                        match yaml::change(&prefix, edit.op, &edit.key, "") {
                                            Ok((span, token)) => {
                                                edit.preview =
                                                    Some(preview_yaml(&prefix, span, &token))
                                            }
                                            Err(e) => p.error = e,
                                        }
                                    } else {
                                        p.error =
                                            lang.text("Заметка изменилась", "Note changed").into();
                                    }
                                    cx.notify();
                                    return;
                                }
                                edit.manual_type = true;
                                edit.set_add_type(kind, cx);
                                p.error.clear();
                                cx.notify();
                            }
                        })),
                );
            }
            form = form.child(types);
        }
        if converting || edit.confirm || edit.op.is_move() {
            form = form.child(div().text_xs().child(if edit.op.is_move() {
                lang.text(
                    "Проверьте новый порядок в текущей заметке.",
                    "Review the new order in the current note.",
                )
            } else {
                lang.text(
                    "Изменится только это свойство в текущей заметке.",
                    "Only this property in the current note will change.",
                )
            }));
            let Some((before, after)) = &edit.preview else {
                return form;
            };
            let mut diff = div()
                .id("property-preview")
                .max_h(px(205.))
                .overflow_y_scroll();
            for (title, value) in [
                (lang.text("Сейчас", "Current"), before),
                (lang.text("После изменения", "After change"), after),
            ] {
                diff = diff
                    .child(
                        div()
                            .text_xs()
                            .text_color(self.accent())
                            .py_1()
                            .child(title),
                    )
                    .child(
                        div()
                            .bg(bg)
                            .rounded_md()
                            .p_2()
                            .map(crate::fonts::code_style)
                            .text_sm()
                            .child(value.clone()),
                    );
            }
            form = form.child(diff);
        }
        if let Some(extra) = &edit.extra {
            form = form
                .child(Input::new(extra))
                .child(div().text_xs().child(match edit.op {
                    Op::Add(Format::List) if edit.draft.editing.is_some() => {
                        lang.text("Исправьте выбранное значение", "Edit the selected item")
                    }
                    Op::Add(Format::List) => lang.text(
                        "При применении непустое поле добавится последним",
                        "A nonempty input is added last on apply",
                    ),
                    Op::Add(Format::DateTime) => lang.text(
                        "ГГГГ-ММ-ДДTчч:мм или ГГГГ-ММ-ДДTчч:мм:сс",
                        "YYYY-MM-DDThh:mm or YYYY-MM-DDThh:mm:ss",
                    ),
                    Op::Add(Format::Date) => lang.text("ГГГГ-ММ-ДД", "YYYY-MM-DD"),
                    Op::Add(Format::Boolean) => lang.text("true или false", "true or false"),
                    Op::Add(Format::Number) => {
                        lang.text("Десятичный разделитель — точка", "Use a decimal point")
                    }
                    _ => lang.text(
                        "Кавычки добавятся автоматически",
                        "Quotes will be added automatically",
                    ),
                }));
        }
        if !edit.confirm
            && matches!(
                edit.op,
                Op::Add(Format::Text | Format::List) | Op::Value(_) | Op::Append
            )
            && let Some(p) = &self.picker
        {
            form = form.children(edit.draft.controls(
                self,
                edit.op,
                edit.extra.as_ref().unwrap_or(&p.input),
                cx,
                Self::stage_property,
            ));
            form = form.children(edit.completion.buttons(
                self,
                edit.extra.as_ref().unwrap_or(&p.input),
                cx,
                Self::choose_property_link,
            ));
        }
        if edit.boolean && !edit.confirm {
            form = form.child(self.boolean_controls(current, cx, Self::choose_property_value));
        }
        if let Some(removal) = edit.removal {
            let label = if edit.confirm {
                lang.text("Подтвердить удаление", "Confirm deletion")
            } else {
                removal_label(removal, lang)
            };
            form = form.child(
                div()
                    .id("remove-property")
                    .role(Role::Button)
                    .aria_label(label)
                    .cursor_pointer()
                    .text_color(rgb(if self.appearance.light {
                        0xb32d39
                    } else {
                        0xe27179
                    }))
                    .p_2()
                    .child(label)
                    .on_click(cx.listener(|s, _, w, cx| s.delete_property(w, cx))),
            );
            if edit.confirm {
                return form;
            }
        }
        form = self.date_controls(
            form,
            edit.datetime,
            edit.month.as_deref(),
            current,
            None,
            cx,
            Self::pick_property_date,
        );
        form.child(
            div()
                .id("apply-property")
                .cursor_pointer()
                .rounded_md()
                .bg(bg)
                .p_2()
                .text_center()
                .child(lang.text("Применить", "Apply"))
                .on_click(cx.listener(|s, _, w, cx| s.apply_property(w, cx))),
        )
    }

    fn pick_property_date(&mut self, choice: DatePick, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.picker else { return };
        let picker::Mode::Property(edit) = &mut p.mode else {
            return;
        };
        let input = edit.extra.as_ref().unwrap_or(&p.input).read(cx);
        if input.is_composing() {
            return;
        }
        match choice.resolve(&mut edit.month, edit.datetime, &input.value()) {
            Ok(Some(value)) => self.choose_property_value(&value, w, cx),
            Ok(None) => cx.notify(),
            Err(e) => {
                p.error = e;
                cx.notify();
            }
        }
    }
    pub(super) fn choose_property_value(
        &mut self,
        value: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = &mut self.picker
            && let picker::Mode::Property(edit) = &p.mode
        {
            let input = edit.extra.as_ref().unwrap_or(&p.input);
            if input.read(cx).is_composing() {
                return;
            }
            input.update(cx, |q, cx| {
                q.replace_all(value.to_owned(), w, cx);
                q.focus(w, cx);
            });
            p.error.clear();
            cx.notify();
        }
    }
}

pub(super) fn replace_property_token(
    input: &Entity<EditorState>,
    span: std::ops::Range<usize>,
    token: String,
    w: &mut Window,
    cx: &mut App,
) -> vault::Result<()> {
    let editor = input.read(cx);
    let mut expected = editor.text().clone();
    expected.replace(span.clone(), token.as_str());
    // A form edit replaces one YAML token. Keep body selections on the same text.
    let mut selections = editor.selections();
    let preserve = selections.iter().all(|(r, _)| r.start >= span.end);
    if preserve {
        for (r, _) in &mut selections {
            *r = (r.start - span.len() + token.len())..(r.end - span.len() + token.len());
        }
    }
    input.update(cx, |editor, cx| {
        if !editor.replace_exact_edit(span, token, w, cx) || editor.text() != &expected {
            return Err("Редактор не применил точную замену. Проверьте текст заметки".into());
        }
        if preserve {
            editor.set_selections(selections, cx);
        }
        Ok(())
    })
}

pub(super) enum DatePick {
    Month(String),
    Day(String),
    Step(i32),
}
impl DatePick {
    pub(super) fn resolve(
        self,
        month: &mut Option<String>,
        datetime: bool,
        current: &str,
    ) -> vault::Result<Option<String>> {
        let value = match self {
            Self::Month(next) => {
                *month = Some(next);
                return Ok(None);
            }
            Self::Day(mut day) => {
                if datetime {
                    day.push('T');
                    day.push_str(current.split_once('T').map_or("00:00", |(_, time)| time));
                }
                day
            }
            Self::Step(step) if datetime => {
                yaml::step_time(if step == 0 { "" } else { current }, step)?
            }
            Self::Step(_) => return Ok(None),
        };
        *month = Some(value.split('T').next().unwrap().to_string());
        Ok(Some(value))
    }
}
impl Desk {
    pub(super) fn boolean_controls<T: 'static>(
        &self,
        current: &str,
        cx: &Context<T>,
        pick: fn(&mut T, &str, &mut Window, &mut Context<T>),
    ) -> Div {
        let lang = self.appearance.language;
        let bg = self.selected();
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (id, value, label) in [
            ("yes", "true", lang.text("☑ Отмечено", "☑ Checked")),
            ("no", "false", lang.text("☐ Не отмечено", "☐ Unchecked")),
        ] {
            buttons = buttons.child(
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(if current == value {
                        format!("{label} · {}", lang.text("выбрано", "selected"))
                    } else {
                        label.to_owned()
                    })
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(current == value, |d| d.bg(bg))
                    .hover(move |d| d.bg(bg))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| pick(s, value, w, cx))),
            );
        }
        buttons
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn date_controls<T: 'static>(
        &self,
        mut form: Div,
        datetime: bool,
        selected_month: Option<&str>,
        current: &str,
        existing_days: Option<&vault::DailyMonth>,
        cx: &Context<T>,
        pick: fn(&mut T, DatePick, &mut Window, &mut Context<T>),
    ) -> Div {
        let lang = self.appearance.language;
        let bg = self.selected();
        if datetime {
            let mut clock = div().flex().flex_wrap().items_center().gap_1();
            for (i, (label, step)) in [
                (lang.text("Сейчас", "Now"), 0),
                (lang.text("−1 ч", "−1 h"), -60),
                (lang.text("−1 мин", "−1 min"), -1),
                (lang.text("+1 мин", "+1 min"), 1),
                (lang.text("+1 ч", "+1 h"), 60),
            ]
            .into_iter()
            .enumerate()
            {
                clock = clock.child(
                    div()
                        .id(("property-time", i))
                        .role(Role::Button)
                        .aria_label(label)
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(move |d| d.bg(bg))
                        .child(label)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            pick(s, DatePick::Step(step), w, cx);
                        })),
                );
            }
            form = form.child(clock);
        }
        if let Some(month) = selected_month.and_then(|s| yaml::month(s, 0)) {
            let date = month.first.to_string();
            let today = vault::Journal::default().clock_text(false).ok();
            let selected = current.split('T').next();
            let accent = self.accent();
            let mut header = div().flex().items_center().justify_between();
            for step in [-1, 0, 1] {
                if step == 0 {
                    let months = [
                        lang.text("Январь", "January"),
                        lang.text("Февраль", "February"),
                        lang.text("Март", "March"),
                        lang.text("Апрель", "April"),
                        lang.text("Май", "May"),
                        lang.text("Июнь", "June"),
                        lang.text("Июль", "July"),
                        lang.text("Август", "August"),
                        lang.text("Сентябрь", "September"),
                        lang.text("Октябрь", "October"),
                        lang.text("Ноябрь", "November"),
                        lang.text("Декабрь", "December"),
                    ];
                    header = header.child(format!(
                        "{} {}",
                        months[month.first.month() as usize - 1],
                        month.first.year()
                    ));
                    continue;
                }
                if let Some(next) = yaml::month(&date, step) {
                    header = header.child(
                        div()
                            .id(("month", (step + 1) as usize))
                            .role(Role::Button)
                            .aria_label(if step < 0 {
                                lang.text("Предыдущий месяц", "Previous month")
                            } else {
                                lang.text("Следующий месяц", "Next month")
                            })
                            .cursor_pointer()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .hover(move |d| d.bg(bg))
                            .child(if step < 0 { "‹" } else { "›" })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                pick(s, DatePick::Month(next.first.to_string()), w, cx);
                            })),
                    );
                }
            }
            let mut grid = div().flex().flex_wrap();
            for day in [
                lang.text("Пн", "Mo"),
                lang.text("Вт", "Tu"),
                lang.text("Ср", "We"),
                lang.text("Чт", "Th"),
                lang.text("Пт", "Fr"),
                lang.text("Сб", "Sa"),
                lang.text("Вс", "Su"),
            ] {
                grid = grid.child(
                    div()
                        .w(relative(1. / 7.01))
                        .text_center()
                        .text_xs()
                        .child(day),
                );
            }
            for _ in 0..month.offset {
                grid = grid.child(div().w(relative(1. / 7.01)));
            }
            for d in 1..=month.days {
                let value = format!("{}-{d:02}", &date[..7]);
                let active = selected == Some(value.as_str());
                let has_note = existing_days.is_some_and(|days| days.existing.contains(&d));
                let unresolved = existing_days.is_some_and(|days| days.unresolved.contains(&d));
                let is_today = today.as_deref() == Some(value.as_str());
                grid = grid.child(
                    div()
                        .id(("day", d as usize))
                        .role(Role::Button)
                        .aria_label(format!(
                            "{}{}{}{}{}",
                            value,
                            if unresolved {
                                lang.text(" · проверьте формат имени", " · check filename format")
                            } else {
                                ""
                            },
                            if has_note {
                                lang.text(" · есть заметка", " · note exists")
                            } else {
                                ""
                            },
                            if is_today {
                                lang.text(" · сегодня", " · today")
                            } else {
                                ""
                            },
                            if active {
                                lang.text(" · выбрано", " · selected")
                            } else {
                                ""
                            }
                        ))
                        .when(is_today, |el| {
                            el.text_color(accent).font_weight(FontWeight::SEMIBOLD)
                        })
                        .w(relative(1. / 7.01))
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .text_center()
                        .when(active, |el| el.bg(bg))
                        .hover(move |el| el.bg(bg))
                        .relative()
                        .child(if unresolved {
                            format!("{d} !")
                        } else {
                            d.to_string()
                        })
                        .when(has_note, |cell| {
                            cell.child(
                                div()
                                    .absolute()
                                    .bottom(px(1.))
                                    .left(relative(0.5))
                                    .ml(px(-2.))
                                    .size(px(4.))
                                    .rounded_full()
                                    .bg(accent),
                            )
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            pick(s, DatePick::Day(value.clone()), w, cx);
                        })),
                );
            }
            form = form.child(header).child(grid);
            if let Some(days) = existing_days {
                form = form.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .text_xs()
                        .child(div().size(px(4.)).rounded_full().bg(accent))
                        .child(format!(
                            "{} · {}",
                            lang.text("Дней с заметками", "Days with notes"),
                            days.existing.len()
                        )),
                );
                if !days.unresolved.is_empty() {
                    form = form.child(div().text_xs().text_center().child(lang.text(
                        "! Дата не определяется по имени. Используйте MM и DD или разделители.",
                        "! Cannot determine the date from the filename. Use MM and DD or separators.",
                    )));
                }
            }
            if let Some(today) = today {
                form = form.child(
                    div()
                        .id("property-today")
                        .role(Role::Button)
                        .aria_label(format!("{} · {today}", lang.text("Сегодня", "Today")))
                        .cursor_pointer()
                        .text_color(accent)
                        .rounded_md()
                        .py_1()
                        .text_center()
                        .hover(move |el| el.bg(bg))
                        .child(lang.text("Сегодня", "Today"))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            pick(s, DatePick::Day(today.clone()), w, cx)
                        })),
                );
            }
        }

        form
    }
}
