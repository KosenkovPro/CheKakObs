use super::*;
mod actions;
pub(crate) use actions::{Activation, Handler};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc};
use vault::properties::{Action as Op, Field, Format, Kind};

const PAGE_SIZE: usize = 24;
const PREFIX_LIMIT: usize = 64 * 1024;

pub(crate) fn display_value(v: &vault::properties::Value) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    match v.kind {
        Kind::Text => v
            .internal_link_label()
            .map(Cow::Owned)
            .or_else(|| v.web_destination().map(|(_, label)| Cow::Borrowed(label)))
            .unwrap_or(Cow::Borrowed(&v.text)),
        Kind::Boolean if v.text == "true" => Cow::Borrowed("☑"),
        Kind::Boolean => Cow::Borrowed("☐"),
        Kind::DateTime => Cow::Owned(v.text.replacen('T', " ", 1)),
        _ => Cow::Borrowed(&v.text),
    }
}

pub(super) struct Fields {
    pub(super) id: Arc<()>,
    pub(super) values: Vec<Field>,
    pub(super) source_lines: Option<Vec<String>>,
    line_starts: Vec<usize>,
    offsets: Vec<Vec<Option<vault::properties::ScalarSource>>>,
    // Each entry points to the first value of a field segment on that page.
    pub(super) pages: Vec<Vec<(usize, usize, usize)>>,
}

impl Fields {
    fn line_starts(prefix: &str) -> Vec<usize> {
        std::iter::once(0)
            .chain(prefix.match_indices('\n').map(|(i, _)| i + 1))
            .collect()
    }

    pub(super) fn source_position(
        &self,
        field: usize,
        item: Option<usize>,
        range: std::ops::Range<usize>,
    ) -> Option<(usize, usize, usize)> {
        if let Some(item) = item {
            let map = self.offsets.get(field)?.get(item)?.as_ref()?;
            let original = map.range(range)?;
            let line = self.line_starts.partition_point(|&at| at <= original.start);
            return Some((line, original.start, original.end));
        }
        let row = if self.source_lines.is_some() {
            field
        } else {
            self.values.get(field)?.row
        };
        let at = *self.line_starts.get(row)?;
        Some((row + 1, at + range.start, at + range.end))
    }

    fn source(source: &gpui_component::input::Rope) -> Option<Self> {
        let prefix = crate::properties::bounded_yaml_prefix(source, PREFIX_LIMIT)?;
        let lines: Vec<String> = prefix.lines().map(String::from).collect();
        if lines.len() < 2 || !matches!(lines.last()?.as_str(), "---" | "...") {
            return None;
        }
        let pages = (0..lines.len())
            .step_by(PAGE_SIZE)
            .map(|start| {
                (start..(start + PAGE_SIZE).min(lines.len()))
                    .map(|line| (line, 0, 0))
                    .collect()
            })
            .collect();
        Some(Self {
            id: Arc::new(()),
            values: Vec::new(),
            line_starts: Self::line_starts(&prefix),
            offsets: Vec::new(),
            source_lines: Some(lines),
            pages,
        })
    }

    fn parse(source: &gpui_component::input::Rope) -> Option<Self> {
        let prefix = crate::properties::bounded_yaml_prefix(source, PREFIX_LIMIT)?;
        let values = vault::properties::panel_fields(&prefix).ok()?;
        if values.is_empty() {
            return None;
        }
        let mut pages = Vec::new();
        let mut page = Vec::new();
        let mut remaining = PAGE_SIZE;
        for (i, f) in values.iter().enumerate() {
            let count = f.values.len().max(1);
            let mut start = 0;
            while start < count {
                let end = (start + remaining).min(count);
                page.push((i, start, end.min(f.values.len())));
                remaining -= end - start;
                start = end;
                if remaining == 0 {
                    pages.push(std::mem::take(&mut page));
                    remaining = PAGE_SIZE;
                }
            }
        }
        if !page.is_empty() {
            pages.push(page)
        }
        Some(Self {
            id: Arc::new(()),
            line_starts: Self::line_starts(&prefix),
            offsets: values
                .iter()
                .map(|field| {
                    field
                        .values
                        .iter()
                        .map(|v| v.source_boundaries(&prefix))
                        .collect()
                })
                .collect(),
            values,
            source_lines: None,
            pages,
        })
    }
}

#[derive(Clone, Default)]
pub(super) struct State(Rc<Cell<(bool, usize)>>);

pub(crate) struct Panel<'a> {
    fields: &'a Fields,
    state: &'a State,
}

pub(crate) fn panel<'a>(
    workspace: &vault::Workspace,
    scroll: &'a Viewport,
    map: Option<&'a viewport::Page>,
) -> Option<Panel<'a>> {
    if !workspace.properties || workspace.property_display == vault::PropertyDisplay::Hidden {
        return None;
    }
    let map = map?;
    if workspace.property_display == vault::PropertyDisplay::Source {
        return Some(Panel {
            fields: map
                .yaml
                .get_or_init(|| Fields::source(&map.source))
                .as_ref()?,
            state: &scroll.yaml,
        });
    }
    let fields = map
        .properties
        .get_or_init(|| Fields::parse(&map.source))
        .as_ref()?;
    Some(Panel {
        fields,
        state: &scroll.properties,
    })
}

impl Panel<'_> {
    fn position(&self) -> (bool, usize) {
        let (folded, page) = self.state.0.get();
        (folded, page.min(self.fields.pages.len() - 1))
    }

    pub(crate) fn describe(&self) -> Value {
        let (folded, page) = self.position();
        if let Some(lines) = &self.fields.source_lines {
            return json!({"mode":"source","folded":folded,"page":page,"pages":self.fields.pages.len(),
                "lines":lines.len(),"pageSize":PAGE_SIZE,"firstLine":page*PAGE_SIZE+1,
                "lastLine":((page+1)*PAGE_SIZE).min(lines.len())});
        }
        json!({"mode":"visible","folded":folded,"page":page,"pages":self.fields.pages.len(),
            "fields":self.fields.values.len(),"pageSize":PAGE_SIZE,
            "segments":self.fields.pages[page].iter().map(|&(i,start,end)|
                json!({"field":i,"start":start,"end":end})).collect::<Vec<_>>()})
    }

    pub(crate) fn set(&self, folded: bool, page: Option<usize>) -> Result<(), &'static str> {
        let page = page.unwrap_or(self.position().1);
        if page >= self.fields.pages.len() {
            return Err("Unknown properties page");
        }
        self.state.0.set((folded, page));
        Ok(())
    }

    fn render(
        &self,
        d: &Desk,
        find: Option<&find::Find>,
        from: &str,
        writable: bool,
        run: Handler,
    ) -> Div {
        let lang = d.appearance.language;
        let (folded, page) = self.position();
        if let Some(target) = find.and_then(|f| f.count_properties(self.fields, folded, page)) {
            self.state.0.set((false, target));
        }
        let (folded, page) = self.position();
        let total = self.fields.pages.len();
        let hover = d.chrome_hover();
        let state = self.state.clone();
        let title = if self.fields.source_lines.is_some() {
            "YAML".to_owned()
        } else {
            format!(
                "{} · {}",
                lang.text("Свойства", "Properties"),
                self.fields.values.len()
            )
        };
        let mut header = div().flex().gap_1().items_center().child(
            div()
                .id("reading-properties")
                .tab_index(0)
                .focus_visible(move |el| el.bg(hover))
                .role(Role::Button)
                .aria_label(format!(
                    "{} {}",
                    if folded {
                        lang.text("Развернуть", "Expand")
                    } else {
                        lang.text("Свернуть", "Collapse")
                    },
                    lang.text("свойства", "properties")
                ))
                .flex()
                .items_center()
                .gap_1()
                .flex_1()
                .min_w_0()
                .cursor_pointer()
                .rounded_sm()
                .py_1()
                .hover(move |e| e.bg(hover))
                .child(d.glyph(
                    if folded {
                        Icon::ChevronRight
                    } else {
                        Icon::ChevronDown
                    },
                    14.,
                ))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(title),
                )
                .on_click(move |_, w, cx| {
                    cx.stop_propagation();
                    state.0.set((!folded, page));
                    w.refresh();
                }),
        );
        if !folded && total > 1 {
            for (id, icon, label, to) in [
                (
                    "reading-fields-prev",
                    Icon::Left,
                    lang.text("Предыдущая страница свойств", "Previous properties page"),
                    page.checked_sub(1),
                ),
                (
                    "reading-fields-next",
                    Icon::Right,
                    lang.text("Следующая страница свойств", "Next properties page"),
                    (page + 1 < total).then_some(page + 1),
                ),
            ] {
                if id == "reading-fields-next" {
                    header = header.child(div().text_xs().child(format!("{} / {total}", page + 1)))
                }
                let state = self.state.clone();
                header = header.child(
                    div()
                        .id(id)
                        .role(Role::Button)
                        .aria_label(label)
                        .p_1()
                        .rounded_sm()
                        .child(d.glyph(icon, 14.))
                        .when(to.is_none(), |el| el.opacity(0.35))
                        .when_some(to, |el, to| {
                            el.tab_index(0)
                                .focus_visible(move |el| el.bg(hover))
                                .cursor_pointer()
                                .hover(move |el| el.bg(hover))
                                .on_click(move |_, w, cx| {
                                    cx.stop_propagation();
                                    state.0.set((false, to));
                                    w.refresh();
                                })
                        }),
                );
            }
        }
        let mut body = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap_1()
            .px_2()
            .py_2()
            .mb_2()
            .text_sm()
            .border_b_1()
            .border_color(hover)
            .child(header);
        if folded {
            return body;
        }
        if let Some(lines) = &self.fields.source_lines {
            let mut source = div()
                .flex()
                .flex_col()
                .min_w_0()
                .p_2()
                .rounded_md()
                .bg(hover)
                .map(crate::fonts::code_style);
            for &(i, _, _) in &self.fields.pages[page] {
                let text = match find {
                    Some(f) => f.property_text(i, None, lines[i].clone()),
                    None => StyledText::new(lines[i].clone()),
                };
                source = source.child(div().min_h(px(18.)).child(text));
            }
            return body.child(source);
        }
        for &(i, start, end) in &self.fields.pages[page] {
            let field = &self.fields.values[i];
            let kind = field.conversion_target(&d.workspace);
            let title = d.property_type_hint(field);
            let key = match find {
                Some(f) if start == 0 => f.property_text(i, None, field.key.clone()),
                _ => StyledText::new(field.key.clone()),
            };
            let editable = writable && !field.read_only;
            let icon = div()
                .flex_none()
                .px_1()
                .child(d.property_type_glyph(field, 15.));
            let label = div()
                .min_w_0()
                .flex_1()
                .px_1()
                .when(find.is_none(), |e| e.truncate())
                .child(key);
            let mut name = div()
                .id(("reading-field", i))
                .w(relative(0.32))
                .min_w_0()
                .flex()
                .gap_1()
                .items_center();
            name = if let Some(kind) = kind.filter(|_| editable) {
                name.child(
                    self.edit_action(from, i, Op::Convert(kind))
                        .decorate_with_hint(icon, d, run.clone(), Some(&title)),
                )
            } else {
                name.child(icon)
            };
            name = if editable {
                let key = self
                    .edit_action(from, i, Op::Rename)
                    .decorate(label, d, run.clone());
                name.child(self.reorder(key, d, from, i, None, run.clone()))
            } else {
                name.child(self.search_menu(
                    label.id(("reading-key", i)),
                    d,
                    from,
                    i,
                    None,
                    run.clone(),
                ))
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                })
            };
            let mut values = div().flex().flex_wrap().min_w_0().flex_1().gap_1();
            if field.values.is_empty() {
                values = values.child(div().opacity(0.6).child(lang.text("Пусто", "Empty")))
            }
            for (offset, v) in field.values[start..end].iter().enumerate() {
                let item = start + offset;
                let checked = v.text == "true";
                let text = if v.text.is_empty() {
                    lang.text("Пусто", "Empty").to_owned()
                } else {
                    display_value(v).into_owned()
                };
                let text = match find {
                    Some(f) => f.property_text(i, Some(start + offset), text),
                    None => StyledText::new(text),
                };
                let element = div()
                    .min_w_0()
                    .max_w_full()
                    .px_1()
                    .when(field.list, |el| el.rounded_md().bg(hover))
                    .when(v.text.is_empty(), |el| el.opacity(0.6))
                    .map(|el| {
                        if v.kind == Kind::Boolean && !find.is_some_and(|f| f.property_hit(i, item))
                        {
                            el.flex().items_center().child(d.property_mark(checked))
                        } else {
                            el.child(text)
                        }
                    });
                values = if let Some(action) = self.activation(d, from, i, start + offset) {
                    let link = action.decorate(element, d, run.clone());
                    if editable {
                        let pencil = div()
                            .flex_none()
                            .px_1()
                            .text_color(d.muted_text())
                            .child(d.glyph(Icon::RenameView, 13.));
                        let edit = self
                            .edit_action(from, i, Op::Value(start + offset))
                            .decorate(pencil, d, run.clone());
                        let group = div()
                            .id(SharedString::from(format!(
                                "reader-link-{i}-{}",
                                start + offset
                            )))
                            .flex()
                            .min_w_0()
                            .max_w_full()
                            .items_center()
                            .child(link)
                            .child(edit);
                        values.child(self.reorder(
                            group,
                            d,
                            from,
                            i,
                            Some(start + offset),
                            run.clone(),
                        ))
                    } else {
                        values.child(self.search_menu(
                            link,
                            d,
                            from,
                            i,
                            Some(start + offset),
                            run.clone(),
                        ))
                    }
                } else if editable {
                    let action = if v.kind == Kind::Boolean {
                        self.check_action(from, i, item, checked)
                    } else {
                        self.edit_action(from, i, Op::Value(item))
                    };
                    let value = action.decorate(element, d, run.clone());
                    values.child(self.reorder(value, d, from, i, Some(start + offset), run.clone()))
                } else {
                    let element = element.id(SharedString::from(format!(
                        "reading-value-{i}-{}",
                        start + offset
                    )));
                    let element = element.when(v.kind == Kind::Boolean, |e| {
                        e.role(Role::CheckBox)
                            .aria_label(format!(
                                "{} · {}",
                                field.key,
                                lang.text("Только чтение", "Read only")
                            ))
                            .aria_toggled(if checked {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .opacity(0.7)
                    });
                    values.child(self.search_menu(
                        element,
                        d,
                        from,
                        i,
                        Some(start + offset),
                        run.clone(),
                    ))
                };
            }
            if editable && (field.list || field.values.is_empty()) && end == field.values.len() {
                let plus = div()
                    .px_1()
                    .text_color(d.muted_text())
                    .child(d.glyph(Icon::Add, 14.));
                values = values.child(self.edit_action(from, i, Op::Append).decorate(
                    plus,
                    d,
                    run.clone(),
                ));
            }
            body = body.child(div().flex().gap_2().py_1().child(name).child(values));
        }
        if writable {
            let add = div()
                .px_1()
                .py_1()
                .flex()
                .items_center()
                .gap_2()
                .text_color(d.muted_text())
                .child(d.glyph(Icon::Add, 15.))
                .child(lang.text("Добавить свойство", "Add property"));
            body = body.child(
                self.edit_action(from, 0, Op::Add(Format::Text))
                    .decorate(add, d, run),
            );
        }
        body
    }
}

// Reader scroll targets use child indices. Keep the header outside the first
// row's source actions, while placing both in the same measured child.
pub(crate) struct Content {
    page: Stateful<Div>,
    header: Option<Div>,
    height: Rc<Cell<Pixels>>,
}
impl Content {
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep layout inputs separate from the state of the rendered view"
    )]
    pub(crate) fn new(
        page: Stateful<Div>,
        d: &Desk,
        scroll: &Viewport,
        map: Option<&viewport::Page>,
        find: Option<&find::Find>,
        from: &str,
        writable: bool,
        run: Handler,
    ) -> Self {
        let header =
            panel(&d.workspace, scroll, map).map(|p| p.render(d, find, from, writable, run));
        let height = scroll.header_height.clone();
        if header.is_none() {
            height.set(px(0.));
        }
        Self {
            page,
            header,
            height,
        }
    }
    pub(crate) fn child(mut self, row: impl IntoElement) -> Self {
        self.page = if let Some(header) = self.header.take() {
            let height = self.height.clone();
            self.page.child(
                div()
                    .min_w_0()
                    .child(header)
                    .child(row)
                    .on_children_prepainted(move |children, _, _| {
                        if let [head, body] = children.as_slice() {
                            height.set(body.top() - head.top());
                        }
                    }),
            )
        } else {
            self.page.child(row)
        };
        self
    }
    pub(crate) fn finish(self) -> Stateful<Div> {
        if self.header.is_some() {
            self.height.set(px(0.));
        }
        self.page.children(self.header)
    }
}
