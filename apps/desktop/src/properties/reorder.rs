use super::*;

#[derive(Clone)]
enum Origin {
    Editor(EntityId, Rope),
    Reading(std::sync::Weak<()>, usize),
}

#[derive(Clone)]
struct Drag {
    origin: Origin,
    key: String,
    field: usize,
    item: Option<usize>,
    title: String,
    accent: Rgba,
}

fn caption(field: &yaml::Field, item: Option<usize>) -> String {
    let title = item.map_or(field.key.as_str(), |i| field.values[i].text.as_str());
    let mut chars = title.chars();
    let mut label = chars.by_ref().take(128).collect::<String>();
    if chars.next().is_some() {
        label.push('…');
    }
    label
}

impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let accent = self.accent;
        let dark = accent.r * 0.299 + accent.g * 0.587 + accent.b * 0.114 > 0.55;
        let position = self.item.unwrap_or(self.field) + 1;
        div()
            .rounded_md()
            .py_1()
            .px_2()
            .max_w(px(280.))
            .shadow_md()
            .border_1()
            .border_color(accent.opacity(0.55))
            .bg(rgb(if dark { 0x22212a } else { 0xffffff }))
            .flex()
            .items_center()
            .gap_2()
            .text_sm()
            .child(
                div()
                    .flex_none()
                    .text_color(accent)
                    .child(position.to_string()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(if dark { 0xeeeaf6 } else { 0x292634 }))
                    .child(self.title.clone()),
            )
    }
}

impl Drag {
    fn operation(&self, target: &Self) -> Option<Op> {
        match (&self.origin, &target.origin) {
            (Origin::Editor(a, before), Origin::Editor(b, now))
                if a == b && ropes_are_instances(before, now) => {}
            (Origin::Reading(a, page), Origin::Reading(b, other))
                if a.ptr_eq(b) && page == other && a.strong_count() != 0 => {}
            _ => return None,
        }
        match (self.item, target.item) {
            (None, None) if self.field != target.field => Some(Op::MoveProperty(target.field)),
            (Some(from), Some(to)) if self.key == target.key && from != to => {
                Some(Op::MoveItem { from, to })
            }
            _ => None,
        }
    }
}

pub(crate) fn title(op: Op, key: &str, lang: vault::UiLanguage) -> Option<String> {
    match op {
        Op::MoveProperty(to) => Some(format!(
            "{} «{key}» {} {}?",
            lang.text("Переместить", "Move"),
            lang.text("на позицию", "to position"),
            to + 1
        )),
        Op::MoveItem { from, to } => Some(format!(
            "«{key}» · {} {} {} {}?",
            lang.text("Переместить элемент", "Move item"),
            from + 1,
            lang.text("на позицию", "to position"),
            to + 1
        )),
        _ => None,
    }
}

pub(crate) struct Target<'a> {
    pub owner: EntityId,
    pub snapshot: &'a Rope,
    pub field: &'a yaml::Field,
    pub index: usize,
    pub accent: Rgba,
}

impl Target<'_> {
    pub fn bind<T: 'static>(
        &self,
        el: Stateful<Div>,
        item: Option<usize>,
        cx: &Context<T>,
        apply: impl Fn(&mut T, String, Op, &Rope, &mut Window, &mut Context<T>) + 'static,
    ) -> Stateful<Div> {
        let snapshot = self.snapshot.clone();
        let owner = cx.weak_entity();
        self.bind_action(el, item, move |key, op, w, cx| {
            let _ = owner.update(cx, |s, cx| apply(s, key, op, &snapshot, w, cx));
        })
    }

    pub(super) fn bind_action(
        &self,
        el: Stateful<Div>,
        item: Option<usize>,
        apply: impl Fn(String, Op, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        if self.field.read_only
            || item.is_some() && (!self.field.list || self.field.values.len() < 2)
        {
            return el;
        }
        let target = Drag {
            origin: Origin::Editor(self.owner, self.snapshot.clone()),
            key: self.field.key.clone(),
            field: self.index,
            item,
            accent: self.accent,
            title: caption(self.field, item),
        };
        target.bind(el, self.accent, move |drag, op, w, cx| {
            apply(drag.key.clone(), op, w, cx);
        })
    }
}

impl Drag {
    fn bind(
        self,
        el: Stateful<Div>,
        accent: Rgba,
        apply: impl Fn(&Drag, Op, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let hover = self.clone();
        el.on_drag(self.clone(), |drag, _, _, cx| cx.new(|_| drag.clone()))
            .drag_over::<Drag>(move |d, drag, _, _| {
                if drag.operation(&hover).is_some() {
                    d.bg(accent.opacity(0.25))
                } else {
                    d
                }
            })
            .on_drop(move |drag: &Drag, w, cx| {
                if let Some(op) = drag.operation(&self) {
                    cx.stop_propagation();
                    apply(drag, op, w, cx);
                }
            })
    }
}

pub(crate) fn has_neighbor(fields: &[yaml::Field], index: usize) -> bool {
    yaml::can_move_field(fields, index, index.saturating_sub(1))
        || yaml::can_move_field(fields, index, index.saturating_add(1))
}

pub(crate) fn movement(
    fields: &[yaml::Field],
    index: usize,
    item: Option<usize>,
    to: usize,
) -> Option<Op> {
    let field = fields.get(index).filter(|f| !f.read_only)?;
    match item {
        None if yaml::can_move_field(fields, index, to) => Some(Op::MoveProperty(to)),
        Some(from)
            if field.list && from != to && from < field.values.len() && to < field.values.len() =>
        {
            Some(Op::MoveItem { from, to })
        }
        _ => None,
    }
}

pub(crate) struct ReadingTarget<'a> {
    pub fields: &'a Arc<()>,
    pub page: usize,
    pub index: usize,
    pub field: &'a yaml::Field,
    pub accent: Rgba,
}
impl ReadingTarget<'_> {
    pub fn bind(
        &self,
        el: Stateful<Div>,
        item: Option<usize>,
        apply: impl Fn(usize, String, Op, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        if self.field.read_only
            || item.is_some() && (!self.field.list || self.field.values.len() < 2)
        {
            return el;
        }
        let drag = Drag {
            origin: Origin::Reading(Arc::downgrade(self.fields), self.page),
            field: self.index,
            key: self.field.key.clone(),
            item,
            accent: self.accent,
            title: caption(self.field, item),
        };
        drag.bind(el, self.accent, move |src, op, w, cx| {
            apply(src.field, src.key.clone(), op, w, cx)
        })
    }
}
