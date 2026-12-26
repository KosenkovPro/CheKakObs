use super::*;
use yaml::Field;
const EXCERPTS: usize = 12;
pub(crate) enum Event {
    Edit(String, Op),
    Source(usize, bool),
    Page(usize, usize),
}
pub(crate) fn matches_field(f: &Field, q: &str) -> bool {
    q.is_empty()
        || f.key.to_lowercase().contains(q)
        || f.values.iter().any(|v| v.text.to_lowercase().contains(q))
}

impl Desk {
    pub(crate) fn render_properties(
        &self,
        fields: &vault::Result<Vec<Field>>,
        source: Option<(EntityId, &Rope)>,
        _main: bool,
        q: &str,
        limit: usize,
        expanded: Option<(usize, usize)>,
        click: impl Fn(&mut Desk, Event, &mut Window, &mut Context<Desk>) + Clone + 'static,
        cx: &Context<Self>,
    ) -> (Div, Vec<Div>, usize) {
        let writable = source.is_some()
            && fields
                .as_ref()
                .is_ok_and(|fs| fs.iter().all(|f| !f.read_only));
        let mut header = div().flex().flex_wrap().gap_1().items_center();
        let mut rows = Vec::new();
        let hover = self.selected();
        let accent = self.accent();
        let mut id = 0usize;
        let mut button = |label: String, row: usize, action: Option<(String, Op)>| {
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
                    let op = if let Some((key, op)) = &action
                        && writable
                    {
                        Event::Edit(key.clone(), *op)
                    } else {
                        Event::Source(row, event.modifiers().control || event.modifiers().platform)
                    };
                    click(d, op, w, cx)
                }))
        };
        header = header.child(button("Открыть YAML".into(), 0, None).text_color(accent));
        let fields = match fields {
            Ok(fs) => fs,
            Err(error) => return (header, vec![div().child(error.clone())], 1),
        };
        if writable {
            header = header.child(
                button(
                    "+ Свойство".into(),
                    0,
                    Some((String::new(), Op::Add(Format::Text))),
                )
                .text_color(accent),
            );
        } else {
            header = header.child(div().text_xs().child("Только просмотр"));
        }
        let mut count = 0;
        #[cfg(all(test, windows))]
        let mut first_value = true;
        for (i, f) in fields
            .iter()
            .enumerate()
            .filter(|(_, f)| matches_field(f, q))
        {
            count += 1;
            if count > limit {
                continue;
            }
            let edit = |op| Some((f.key.clone(), op));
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
                    click(d, Event::Edit(key, op), w, cx)
                })
            };
            let mut title = div().flex().items_center().gap_1().child(
                movable(button(f.key.clone(), f.row, edit(Op::Rename)), None)
                    .truncate()
                    .min_w_0()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD),
            );
            if let Some(kind) = f.format()
                && let Some((_, label)) = crate::properties::TYPES.iter().find(|(k, _)| *k == kind)
            {
                let preferred = self.workspace.property_type(&f.key).unwrap_or(kind);
                let caption = if preferred == kind {
                    (*label).to_owned()
                } else {
                    format!("{label} → {}", type_label(preferred))
                };
                title = title.child(
                    button(caption, f.row, edit(Op::Convert(preferred)))
                        .text_color(accent)
                        .text_xs(),
                );
            }
            title = title.child(button(format!("↗ {}", f.row + 1), f.row, None).text_xs());
            let mut values = div().flex().flex_wrap().gap_1().min_w_0();
            let show_all = q.is_empty() || f.key.to_lowercase().contains(q);
            let start = expanded
                .filter(|(k, _)| *k == i)
                .map_or(0, |(_, start)| start);
            let mut matches = f
                .values
                .iter()
                .enumerate()
                .filter(|(_, v)| show_all || v.text.to_lowercase().contains(q))
                .skip(start);
            for (j, v) in matches.by_ref().take(EXCERPTS) {
                let label = if v.text.is_empty() {
                    "Пусто".to_owned()
                } else if f.read_only && v.text.len() > 512 {
                    format!("{}…", &v.text[..v.text.floor_char_boundary(512)])
                } else {
                    v.text.clone()
                };
                let value = movable(button(label, f.row, edit(Op::Value(j))), Some(j))
                    .when(f.list, |b| b.bg(hover));
                #[cfg(all(test, windows))]
                let value = if _main && first_value {
                    smoke::toolbar_point(value, 188600)
                } else {
                    value
                };
                values = values.child(value);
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
                values = values
                    .child(button("+ Значение".into(), f.row, edit(Op::Append)).text_color(accent));
            }
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .border_b_1()
                    .border_color(hover)
                    .py_1()
                    .child(title)
                    .child(values),
            );
        }
        (header.child(format!("Свойства · {count}")), rows, count)
    }
}
