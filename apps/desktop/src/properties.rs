use super::*;
use vault::properties::{self as yaml, Action as Op, Format, Kind};

use gpui_component::RopeExt;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;
mod catalog;
pub(crate) use catalog::CatalogPanel;
mod panel;
pub(crate) mod reorder;
pub(crate) mod rows;
pub(crate) use panel::Panel;
// The YAML parser only consumes the opening block. Preserve offsets and
// avoid flattening the Markdown body when a note is large.
pub(crate) fn yaml_prefix(text: &Rope) -> String {
    let first: String = text.chars().take(5).collect();
    if !matches!(first.as_str(), "---" | "---\r")
        && !first.starts_with("---\n")
        && !first.starts_with("---\r\n")
    {
        return String::new();
    }
    let mut prefix = String::new();
    let mut line = 0;
    for ch in text.chars() {
        prefix.push(ch);
        if ch == '\n' {
            if line > 0 && matches!(&prefix[line..], "---\n" | "...\n" | "---\r\n" | "...\r\n") {
                break;
            }
            line = prefix.len();
        }
    }
    prefix
}
pub(crate) fn parse_fields(text: &Rope) -> vault::Result<Vec<yaml::Field>> {
    yaml::fields(&yaml_prefix(text))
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
                .aria_label(format!("Удалить элемент {} из списка «{}»", index + 1, key))
                .px_1()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(rgba(0xe2717933)))
                .tooltip(|w, cx| {
                    gpui_component::tooltip::Tooltip::new("Удалить элемент…").build(w, cx)
                })
                .child("×"),
        )
}

pub(super) fn removal_action(op: Op, list: bool) -> Option<Op> {
    match op {
        Op::Rename => Some(Op::Delete),
        Op::Value(i) if list => Some(Op::RemoveItem(i)),
        _ => None,
    }
}

pub(super) fn removal_label(op: Op) -> &'static str {
    if op == Op::Delete {
        "Удалить свойство…"
    } else {
        "Удалить элемент…"
    }
}

pub(super) struct Edit {
    owner: EntityId,
    window: Option<AnyWindowHandle>,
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

fn type_label(kind: Format) -> &'static str {
    TYPES
        .iter()
        .find(|(k, _)| *k == kind)
        .expect("known format")
        .1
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

    pub(crate) fn guard_property_input(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.picker.as_mut() else {
            return true;
        };
        let picker::Mode::Property(edit) = &p.mode else {
            return true;
        };
        let input = p.input.read(cx);
        let pending = input.is_composing()
            || input.value().as_ref() != edit.value
            || edit.extra.as_ref().is_some_and(|q| {
                let extra = q.read(cx);
                extra.is_composing() || !extra.value().is_empty()
            })
            || edit.op != edit.initial_op;
        if pending {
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
            && self.workspace.live
            && self.workspace.properties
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
            .child(controls)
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
        let editor = t.e.clone();
        let rows = t.live.1.property_rows.get();
        let scroll = t.live.1.property_scroll.clone();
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
            let change_type =
                field.format().map(|kind| {
                    let src = snapshot.clone();
                    let cmd = command(Op::Convert(kind));
                    let symbol = match kind {
                        Format::Text => "Aa",
                        Format::Number => "123",
                        Format::Date => "▦",
                        Format::Boolean => "☑",
                        Format::List => "☷",
                        Format::DateTime => "◷",
                    };
                    let label = TYPES.iter().find(|(k, _)| *k == kind).unwrap().1;
                    let bg = self.selected();
                    div()
                        .id(("property-format", field.row))
                        .flex_none()
                        .w(px(32.))
                        .text_center()
                        .text_xs()
                        .rounded_md()
                        .py_1()
                        .cursor_pointer()
                        .text_color(self.accent())
                        .hover(move |d| d.bg(bg))
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(format!("{label} · Изменить тип"))
                                .build(w, cx)
                        })
                        .child(symbol)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.edit_field(cmd.clone(), &src, owner, w, cx)
                        }))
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
                let label = match v.kind {
                    Kind::DateTime => format!("◷  {}", v.text.replace('T', " ")),
                    Kind::Date => format!("▦  {}", v.text),
                    Kind::Boolean => {
                        if v.text == "true" {
                            "☑".into()
                        } else {
                            "☐".into()
                        }
                    }
                    _ if v.text.is_empty() => "Пусто".into(),
                    _ => v.text.clone(),
                };
                let value = div()
                    .id(("prop", id))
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
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .max_w_full()
                    .truncate()
                    .cursor_pointer()
                    .min_w_0()
                    .hover(move |d| d.bg(color).underline())
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.edit_field(cmd.clone(), &src, owner, w, cx)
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
                    values = values.child(list_chip(value, &field.key, i, color, button));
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
                        .id(("append-property", field.row))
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
                        .child(if empty { "+ Значение" } else { "+" })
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
                                .id(("property-name", field.row))
                                .cursor_pointer()
                                .hover(|d| d.underline())
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.edit_field(rename.clone(), &src, owner, w, cx)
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
        parse_fields(tab.e.read(cx).committed_text())?;
        let extra = cx.new(|cx| InputState::new(w, cx).placeholder("Значение"));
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
            owner: tab.e.entity_id(),
            window: tab.popout,
            snapshot: tab.e.read(cx).committed_text().clone(),
            heading: "Добавить свойство".into(),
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
        self.start_picker(picker::Mode::Property(edit), w, cx);
        Ok(())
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
        let field = fields
            .iter()
            .find(|f| f.key == key)
            .ok_or("Свойство не найдено")?;
        let (heading, initial, month) = match op {
            Op::MoveItem { .. } | Op::MoveProperty(_) => (
                reorder::title(op, &key).ok_or("Недоступное действие")?,
                String::new(),
                None,
            ),
            Op::Convert(_) => (
                format!("Изменить тип свойства «{key}»"),
                String::new(),
                None,
            ),
            Op::Rename => (format!("Переименовать свойство «{key}»"), key.clone(), None),
            Op::Append => (format!("{key} · Добавить значение"), String::new(), None),
            Op::Value(index) => {
                let value = field.values.get(index).ok_or("Значение не найдено")?;
                let kind = match value.kind {
                    Kind::Text => "Текст",
                    Kind::Number => "Число",
                    Kind::Boolean => "true / false",
                    Kind::DateTime => "Дата и время · ГГГГ-ММ-ДДTчч:мм",
                    Kind::Date => "Дата · ГГГГ-ММ-ДД",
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
        let edit = Edit {
            owner: tab.e.entity_id(),
            window: tab.popout,
            snapshot: tab.e.read(cx).committed_text().clone(),
            heading,
            inline: false,
            datetime: matches!(op,Op::Value(i) if field.values[i].kind==Kind::DateTime),
            boolean: matches!(op,Op::Value(i) if field.values[i].kind==Kind::Boolean),
            key,
            op,
            manual_type: false,
            initial_op: op,
            extra: None,
            confirm: false,
            removal: removal_action(op, field.list),
            preview: if op.is_move() {
                let prefix = yaml_prefix(&snapshot);
                let (span, token) = yaml::change(&prefix, op, &field.key, "")?;
                Some(preview_yaml(&prefix, span, &token))
            } else if let Op::Convert(kind) = op
                && field.format() != Some(kind)
            {
                let prefix = yaml_prefix(&snapshot);
                yaml::change(&prefix, op, &field.key, "")
                    .ok()
                    .map(|(span, token)| preview_yaml(&prefix, span, &token))
            } else {
                None
            },
            path,
            revision,
            value: initial,
            month,
        };
        self.start_picker(picker::Mode::Property(edit), w, cx);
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
            yaml::change(&text, edit.op, &input, &extra.read(cx).value())?
        } else {
            yaml::change(&text, edit.op, &edit.key, &input)?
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
            self.tabs[self.active].reading = false;
            self.persist_property(e.entity_id(), dirty, w, cx)?;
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
        self.status = "Свойство изменено · Ctrl+Z для отмены".into();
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
                let prefix = yaml_prefix(&edit.snapshot);
                match yaml::change(&prefix, removal, &edit.key, "") {
                    Ok((span, token)) => {
                        edit.preview = Some(preview_yaml(&prefix, span, &token));
                        edit.heading = if let Op::RemoveItem(i) = removal {
                            format!("Удалить элемент {} из списка «{}»?", i + 1, edit.key)
                        } else {
                            format!("Удалить свойство «{}» со всеми значениями?", edit.key)
                        };
                        edit.confirm = true;
                        edit.inline = false;
                        p.error.clear();
                    }
                    Err(message) => p.error = message,
                }
            } else if let Err(e) = self.patch_property(true, w, cx)
                && let Some(p) = &mut self.picker
            {
                p.error = e;
            }
            cx.notify();
        }
    }

    pub(crate) fn property_suggestions(&self, input: &Entity<InputState>, cx: &App) -> Option<Div> {
        if self.workspace.property_types.is_empty() || input.read(cx).is_composing() {
            return None;
        }
        let query = input.read(cx).value().to_lowercase();
        let mut options = div().flex().flex_wrap().gap_1().text_xs();
        let mut any = false;
        for (i, (key, (name, kind))) in self
            .workspace
            .property_types
            .range(query.clone()..)
            .take_while(|(k, _)| k.starts_with(&query))
            .take(5)
            .enumerate()
        {
            if key == &query {
                continue;
            }
            any = true;
            let name = name.clone();
            let input = input.clone();
            options = options.child(
                div()
                    .id(("suggest-property", i))
                    .role(Role::Button)
                    .cursor_pointer()
                    .px_1()
                    .rounded_sm()
                    .bg(self.selected())
                    .max_w_full()
                    .truncate()
                    .child(format!("{name} · {}", type_label(*kind)))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(move |_, w, cx| {
                        if !input.read(cx).is_composing() {
                            input.update(cx, |q, cx| q.set_value(name.clone(), w, cx));
                        }
                    }),
            );
        }
        any.then_some(options)
    }

    pub(super) fn property_form(
        &self,
        edit: &Edit,
        query: &str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let bg = self.selected();
        let extra_text = edit.extra.as_ref().map(|q| q.read(cx).value());
        let current = extra_text.as_ref().map_or(query, |text| text.as_ref());
        let mut tools = div().flex().flex_wrap().items_center().gap_1();
        if let Some(p) = &self.picker
            && !edit.confirm
        {
            match edit.op {
                Op::Add(_) | Op::Rename => {
                    tools = tools.child(copy_field_input(&p.input, "Копировать имя"))
                }
                Op::Value(_) | Op::Append => {
                    tools = tools.child(copy_field_input(&p.input, "Копировать значение"))
                }
                _ => {}
            }
            if let Some(extra) = &edit.extra {
                tools = tools.child(copy_field_input(extra, "Копировать значение"));
            }
        }
        tools = tools.child(
            div()
                .id("cancel-property-form")
                .role(Role::Button)
                .cursor_pointer()
                .px_2()
                .py_1()
                .text_xs()
                .child("Отменить")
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
            return form.child(
                div()
                    .text_sm()
                    .child("Источник изменился или недоступен. Скопируйте ввод перед отменой."),
            );
        }
        if matches!(edit.op, Op::Add(_))
            && let Some(p) = &self.picker
        {
            form = form.children(self.property_suggestions(&p.input, cx));
        }
        let converting = matches!(edit.op, Op::Convert(_));
        if edit.extra.is_some() || converting {
            let mut types = div().flex().flex_wrap().gap_1();
            for (i, (kind, label)) in TYPES.into_iter().enumerate() {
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
                                        p.error = "Заметка изменилась".into();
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
                "Проверьте новый порядок в текущей заметке."
            } else {
                "Изменится только это свойство в текущей заметке."
            }));
            let Some((before, after)) = &edit.preview else {
                return form;
            };
            let mut diff = div()
                .id("property-preview")
                .max_h(px(205.))
                .overflow_y_scroll();
            for (title, value) in [("Сейчас", before), ("После изменения", after)]
            {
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
                            .font_family(crate::fonts::mono())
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
                    Op::Add(Format::List) => "Введите первый элемент или оставьте список пустым",
                    Op::Add(Format::DateTime) => "ГГГГ-ММ-ДДTчч:мм или ГГГГ-ММ-ДДTчч:мм:сс",
                    Op::Add(Format::Date) => "ГГГГ-ММ-ДД",
                    Op::Add(Format::Boolean) => "true или false",
                    Op::Add(Format::Number) => "Десятичный разделитель — точка",
                    _ => "Кавычки добавятся автоматически",
                }));
        }
        if edit.boolean && !edit.confirm {
            let mut buttons = div().flex().gap_2();
            for (id, value, label) in [
                ("yes", "true", "☑ Отмечено"),
                ("no", "false", "☐ Не отмечено"),
            ] {
                buttons = buttons.child(
                    div()
                        .id(id)
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .when(current == value, |d| d.bg(bg))
                        .hover(move |d| d.bg(bg))
                        .child(label)
                        .on_click(
                            cx.listener(move |s, _, w, cx| s.choose_property_value(value, w, cx)),
                        ),
                );
            }
            form = form.child(buttons);
        }
        if let Some(removal) = edit.removal {
            let label = if edit.confirm {
                "Подтвердить удаление"
            } else {
                removal_label(removal)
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
            cx,
            |s, choice, w, cx| {
                let Some(p) = &mut s.picker else { return };
                let picker::Mode::Property(edit) = &mut p.mode else {
                    return;
                };
                let input = edit.extra.as_ref().unwrap_or(&p.input).read(cx);
                if input.is_composing() {
                    return;
                }
                match choice.resolve(&mut edit.month, edit.datetime, &input.value()) {
                    Ok(Some(value)) => s.choose_property_value(&value, w, cx),
                    Ok(None) => cx.notify(),
                    Err(e) => {
                        p.error = e;
                        cx.notify();
                    }
                }
            },
        );
        form.child(
            div()
                .id("apply-property")
                .cursor_pointer()
                .rounded_md()
                .bg(bg)
                .p_2()
                .text_center()
                .child("Применить")
                .on_click(cx.listener(|s, _, w, cx| s.apply_property(w, cx))),
        )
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
                q.set_value(value.to_owned(), w, cx);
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
    pub(super) fn date_controls<T: 'static>(
        &self,
        mut form: Div,
        datetime: bool,
        selected_month: Option<&str>,
        current: &str,
        cx: &Context<T>,
        pick: fn(&mut T, DatePick, &mut Window, &mut Context<T>),
    ) -> Div {
        let bg = self.selected();
        if datetime {
            let mut clock = div().flex().flex_wrap().items_center().gap_1();
            for (i, (label, step)) in [
                ("Сейчас", 0),
                ("−1 ч", -60),
                ("−1 мин", -1),
                ("+1 мин", 1),
                ("+1 ч", 60),
            ]
            .into_iter()
            .enumerate()
            {
                clock = clock.child(
                    div()
                        .id(("property-time", i))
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
            let mut header = div().flex().items_center().justify_between();
            for step in [-1, 0, 1] {
                if step == 0 {
                    let months = [
                        "Январь",
                        "Февраль",
                        "Март",
                        "Апрель",
                        "Май",
                        "Июнь",
                        "Июль",
                        "Август",
                        "Сентябрь",
                        "Октябрь",
                        "Ноябрь",
                        "Декабрь",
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
            for day in ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"] {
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
                grid = grid.child(
                    div()
                        .id(("day", d as usize))
                        .w(relative(1. / 7.01))
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .text_center()
                        .when(current.split('T').next() == Some(value.as_str()), |el| {
                            el.bg(bg)
                        })
                        .hover(move |el| el.bg(bg))
                        .child(d.to_string())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            pick(s, DatePick::Day(value.clone()), w, cx);
                        })),
                );
            }
            form = form.child(header).child(grid);
        }

        form
    }
}
