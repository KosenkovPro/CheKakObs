use super::*;
use crate::search_panel::SearchOpen;
use crate::sidebar::link_cursor::{Cursor, EXCERPTS, Step};
use yaml::Field;
pub(crate) fn indices(fields: &[Field], q: &str) -> Vec<usize> {
    fields
        .iter()
        .enumerate()
        .filter_map(|(i, f)| matches_field(f, q).then_some(i))
        .collect()
}
pub(crate) fn items<'a>(f: &'a Field, q: &'a str) -> impl Iterator<Item = usize> + 'a {
    let all = q.is_empty() || f.key.to_lowercase().contains(q);
    (0..f.values.len()).filter(move |&i| all || f.values[i].text.to_lowercase().contains(q))
}
#[expect(
    clippy::too_many_arguments,
    reason = "Keep cursor position, filter and navigation scope explicit"
)]
pub(crate) fn step(
    fields: &[Field],
    q: &str,
    cursor: &Cursor,
    start: usize,
    limit: usize,
    expanded: Option<(usize, usize)>,
    scroll: &ScrollHandle,
    dir: &str,
) -> Option<Step> {
    let ids = (!q.is_empty()).then(|| indices(fields, q));
    cursor.group_step(
        fields.len(),
        ids.as_deref(),
        |i| items(&fields[i], q).count(),
        start,
        limit,
        expanded,
        scroll,
        dir,
    )
}
pub(crate) fn selected(
    fields: &[Field],
    q: &str,
    cursor: &Cursor,
    start: usize,
    limit: usize,
    opening: SearchOpen,
    editable: bool,
) -> Option<Event> {
    let (_, f) = fields
        .iter()
        .enumerate()
        .filter(|(_, f)| matches_field(f, q))
        .skip(start)
        .take(limit)
        .find(|(i, _)| cursor.selected.is_none_or(|(id, _)| id == *i))?;
    if opening == SearchOpen::Current
        && editable
        && !fields.iter().any(|f| f.read_only)
        && let Some((_, Some(j))) = cursor.selected
    {
        return Some(value_action(f, items(f, q).nth(j)?));
    }
    Some(Event::Source(f.row, opening))
}

mod menu;
pub(crate) use menu::Inspect;

#[derive(Clone)]
pub(crate) enum Navigation {
    Query(String),
    Web(String),
    Tag {
        name: String,
        toggle: bool,
        exact: bool,
    },
    Link(yaml::PropertyLink, Modifiers),
    Below(yaml::PropertyLink),
}

impl Navigation {
    pub(crate) fn available(&self, d: &Desk, path: &str) -> bool {
        match self {
            Self::Web(url) => d.workspace.web && vault::web::address(url).is_ok(),
            Self::Below(link) => {
                crate::navigation::LinkOpen::supports_split(link.kind)
                    && d.can_split_document(&link.path)
                    && d.v.journal_link_current(&d.workspace.journal, path, link)
            }
            Self::Link(link, _) => d.v.journal_link_current(&d.workspace.journal, path, link),
            Self::Tag { .. } | Self::Query(_) => d.workspace.search_enabled,
        }
    }
}

#[derive(Clone)]
pub(crate) enum Event {
    Navigate(Navigation),
    Inspect(Inspect),
    Edit(String, Op, Option<bool>),
    Source(usize, SearchOpen),
    Page(usize, usize),
}
impl Event {
    pub(crate) fn edit(key: String, op: Op) -> Self {
        Self::Edit(key, op, None)
    }
}

pub(crate) fn checked(value: &yaml::Value) -> Option<bool> {
    match (value.kind, value.text.as_str()) {
        (Kind::Boolean, "true") => Some(true),
        (Kind::Boolean, "false") => Some(false),
        _ => None,
    }
}

pub(crate) fn value_action(field: &Field, item: usize) -> Event {
    Event::Edit(
        field.key.clone(),
        Op::Value(item),
        checked(&field.values[item]),
    )
}

#[cfg(test)]
#[test]
fn filtered_checkbox_uses_source_position_and_preserves_text_editor() {
    let fields = yaml::fields("---\nflags:\n  - true\n  - false\nlabel: 'false'\n---\n").unwrap();
    let item = items(&fields[0], "false").next().unwrap();
    assert!(matches!(
        value_action(&fields[0], item),
        Event::Edit(_, Op::Value(1), Some(false))
    ));
    assert!(matches!(
        value_action(&fields[0], 0),
        Event::Edit(_, Op::Value(0), Some(true))
    ));
    assert!(matches!(
        value_action(&fields[1], 0),
        Event::Edit(_, Op::Value(0), None)
    ));
}

pub(crate) fn matches_field(f: &Field, q: &str) -> bool {
    q.is_empty()
        || f.key.to_lowercase().contains(q)
        || f.values.iter().any(|v| v.text.to_lowercase().contains(q))
}

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn render_properties(
        &self,
        fields: &vault::Result<Vec<Field>>,
        path: &str,
        source: Option<(EntityId, &Rope)>,
        _main: bool,
        cursor: &Cursor,
        scroll: &ScrollHandle,
        start_field: usize,
        q: &str,
        limit: usize,
        expanded: Option<(usize, usize)>,
        click: impl Fn(&mut Desk, Event, &mut Window, &mut Context<Desk>) + Clone + 'static,
        cx: &Context<Self>,
    ) -> (Div, Vec<Div>, usize) {
        let lang = self.appearance.language;
        let writable = source.is_some()
            && fields
                .as_ref()
                .is_ok_and(|fs| fs.iter().all(|f| !f.read_only));
        let mut header = div().flex().flex_wrap().gap_1().items_center();
        let mut rows = Vec::new();
        let hover = self.selected();
        let accent = self.accent();
        let mut id = 0usize;
        let mut button =
            |label: String, row: usize, action: Option<Event>, search: Option<Inspect>| {
                id += 1;
                let click = click.clone();
                div()
                    .id(("property-rail", id))
                    .role(Role::Button)
                    .cursor_pointer()
                    .rounded_sm()
                    .py_1()
                    .px_1()
                    .max_w_full()
                    .hover(move |d| d.bg(hover))
                    .child(label)
                    .on_click(cx.listener(move |d, event: &ClickEvent, w, cx| {
                        let opening = crate::sidebar::link_menu::source_open(event.modifiers());
                        let op = if matches!(opening, SearchOpen::Place(_))
                            && (row != 0 || action.is_none())
                        {
                            Event::Source(row, opening)
                        } else if let Some(request) = search
                            && opening == SearchOpen::Duplicate
                        {
                            Event::Inspect(request)
                        } else if let Some(action) = &action
                            && writable
                        {
                            action.clone()
                        } else {
                            Event::Source(row, opening)
                        };
                        click(d, op, w, cx)
                    }))
            };
        header = header.child(
            button(lang.text("Открыть YAML", "Open YAML").into(), 0, None, None).text_color(accent),
        );
        let fields = match fields {
            Ok(fs) => fs,
            Err(error) => return (header, vec![div().child(error.clone())], 1),
        };
        let only = yaml::values_only(fields);
        if writable {
            header = header.child(
                button(
                    lang.text("+ Свойство", "+ Add property").into(),
                    0,
                    Some(Event::edit(String::new(), Op::Add(Format::Text))),
                    None,
                )
                .text_color(accent),
            );
        } else {
            header = header.child(
                div()
                    .text_xs()
                    .child(lang.text("Только просмотр", "Read only")),
            );
        }
        let mut count = 0;
        let mut value_id = 0usize;
        #[cfg(all(test, windows))]
        let mut first_value = true;
        for (i, f) in fields
            .iter()
            .enumerate()
            .filter(|(_, f)| matches_field(f, q))
        {
            count += 1;
            if count <= start_field || count > start_field + limit {
                continue;
            }
            let edit =
                |op| (!only || f.allows_nested_edit(op)).then(|| Event::edit(f.key.clone(), op));
            let search = |item: Option<usize>| {
                (self.workspace.search_enabled
                    && yaml::searchable(&f.key, item.map(|j| f.values[j].text.as_str())))
                .then_some(Inspect::Search(i, item))
            };
            let menu = |button, item, link| {
                menu::bind(
                    button,
                    fields,
                    i,
                    item,
                    link,
                    writable,
                    search(item),
                    self,
                    click.clone(),
                    cx,
                )
            };
            let movable = |el: Stateful<Div>, item: Option<usize>| {
                let Some((owner, snapshot)) = source.filter(|_| writable) else {
                    return el;
                };
                let target = reorder::Target {
                    owner,
                    snapshot,
                    field: f,
                    index: i,
                    accent,
                };
                let click = click.clone();
                target.bind(el, item, cx, move |d, key, op, _, w, cx| {
                    click(d, Event::edit(key, op), w, cx)
                })
            };
            let mut title = div()
                .flex()
                .items_center()
                .gap_1()
                .child(self.glyph(property_icon(&f.key, f.format()), 15.))
                .child(
                    movable(
                        button(f.key.clone(), f.row, edit(Op::Rename), search(None)),
                        None,
                    )
                    .truncate()
                    .min_w_0()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .map(|b| menu(b, None, None)),
                );
            if let Some(kind) = f.format() {
                let label = type_label(kind, lang);
                let preferred = f.type_mismatch(&self.workspace).unwrap_or(kind);
                let caption = if preferred == kind {
                    label.to_owned()
                } else {
                    format!("{label} → {}", type_label(preferred, lang))
                };
                title = title.child(
                    button(caption, f.row, edit(Op::Convert(preferred)), None)
                        .text_color(accent)
                        .text_xs(),
                );
            }
            title = title.child(button(format!("↗ {}", f.row + 1), f.row, None, None).text_xs());
            let mut values = div().flex().flex_wrap().gap_1().min_w_0();
            let start = expanded
                .filter(|(k, _)| *k == i)
                .map_or(0, |(_, start)| start);
            let mut matches = items(f, q).enumerate().skip(start);
            for (occurrence, j) in matches.by_ref().take(EXCERPTS) {
                let v = &f.values[j];
                let label = if v.text.is_empty() {
                    lang.text("Пусто", "Empty").to_owned()
                } else if f.read_only && v.text.len() > 512 {
                    format!("{}…", &v.text[..v.text.floor_char_boundary(512)])
                } else {
                    v.text.clone()
                };
                let action = Some(value_action(f, j));
                let value = if let Some(on) = checked(v).filter(|_| writable) {
                    button(String::new(), f.row, action, search(Some(j)))
                        .role(Role::CheckBox)
                        .aria_label(format!("{} · {}", f.key, j + 1))
                        .aria_toggled(if on { Toggled::True } else { Toggled::False })
                        .tab_index(0)
                        .flex()
                        .items_center()
                        .child(self.property_mark(on))
                } else {
                    button(label, f.row, action, search(Some(j)))
                };
                let value = movable(value, Some(j)).when(f.list, |b| b.bg(hover));
                #[cfg(all(test, windows))]
                let value = if _main && first_value {
                    smoke::toolbar_point(value, 188600)
                } else {
                    value
                };
                value_id += 1;
                let link = self.rendered_property_link(path, v);
                let mut cell = div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .max_w_full()
                    .child(menu(value, Some(j), link.clone()));
                if let Some(link) = link {
                    let click = click.clone();
                    cell = cell.child(self.property_link_control(value_id, &link, true).on_click(
                        cx.listener(move |d, event: &ClickEvent, w, cx| {
                            cx.stop_propagation();
                            click(
                                d,
                                Event::Navigate(Navigation::Link(link.clone(), event.modifiers())),
                                w,
                                cx,
                            );
                        }),
                    ));
                }
                if self.workspace.web
                    && let Some(url) = v.web_link()
                {
                    let click = click.clone();
                    cell = cell.child(self.property_web_button(value_id, &url).on_click(
                        cx.listener(move |d, _, w, cx| {
                            cx.stop_propagation();
                            click(d, Event::Navigate(Navigation::Web(url.clone())), w, cx);
                        }),
                    ));
                }
                if let Some((name, button)) = self.property_tag_button(value_id, &f.key, v) {
                    let click = click.clone();
                    cell = cell.child(button.on_click(cx.listener(
                        move |d, event: &ClickEvent, w, cx| {
                            cx.stop_propagation();
                            click(
                                d,
                                Event::Navigate(Navigation::Tag {
                                    name: name.clone(),
                                    toggle: event.modifiers().shift,
                                    exact: false,
                                }),
                                w,
                                cx,
                            );
                        },
                    )));
                }
                values = values.child(cursor.row(cell, (i, Some(occurrence)), scroll, self));
                #[cfg(all(test, windows))]
                {
                    first_value = false;
                }
            }
            for (key, label, to) in [
                ("previous-field-page", "←", start.checked_sub(EXCERPTS)),
                (
                    "next-field-page",
                    "→",
                    matches.next().map(|_| start + EXCERPTS),
                ),
            ] {
                if let Some(to) = to {
                    let click = click.clone();
                    values = values.child(
                        div()
                            .id((key, i))
                            .role(Role::Button)
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .text_color(accent)
                            .child(label)
                            .on_click(
                                cx.listener(move |d, _, w, cx| click(d, Event::Page(i, to), w, cx)),
                            ),
                    );
                }
            }
            if writable && (f.list || f.values.is_empty()) {
                values = values.child(
                    button(
                        lang.text("+ Значение", "+ Add value").into(),
                        f.row,
                        edit(Op::Append),
                        None,
                    )
                    .text_color(accent),
                );
            }
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .border_b_1()
                    .border_color(hover)
                    .py_1()
                    .child(cursor.row(title, (i, None), scroll, self))
                    .child(values),
            );
        }
        (
            header.child(format!("{} · {count}", lang.text("Свойства", "Properties"))),
            rows,
            count,
        )
    }
}
