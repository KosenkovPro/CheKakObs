use super::*;

#[derive(Clone)]
struct Drag {
    owner: EntityId,
    snapshot: Rope,
    key: String,
    field: usize,
    item: Option<usize>,
    title: String,
}

impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .max_w(px(280.))
            .truncate()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.title.clone())
    }
}

impl Drag {
    fn operation(&self, target: &Self) -> Option<Op> {
        if self.owner != target.owner || !ropes_are_instances(&self.snapshot, &target.snapshot) {
            return None;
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

pub(crate) fn title(op: Op, key: &str) -> Option<String> {
    match op {
        Op::MoveProperty(to) => Some(format!("Переместить «{key}» на позицию {}?", to + 1)),
        Op::MoveItem { from, to } => Some(format!(
            "«{key}» · Переместить элемент {} на позицию {}?",
            from + 1,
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
        if self.field.read_only
            || item.is_some() && (!self.field.list || self.field.values.len() < 2)
        {
            return el;
        }
        let target = Drag {
            owner: self.owner,
            snapshot: self.snapshot.clone(),
            key: self.field.key.clone(),
            field: self.index,
            item,
            title: item.map_or_else(
                || self.field.key.clone(),
                |i| self.field.values[i].text.clone(),
            ),
        };
        let hover = target.clone();
        let accent = self.accent;
        el.on_drag(target.clone(), |drag, _, _, cx| cx.new(|_| drag.clone()))
            .drag_over::<Drag>(move |d, drag, _, _| {
                if drag.operation(&hover).is_some() {
                    d.bg(accent.opacity(0.25))
                } else {
                    d
                }
            })
            .on_drop(cx.listener(move |s, drag: &Drag, w, cx| {
                if let Some(op) = drag.operation(&target) {
                    cx.stop_propagation();
                    apply(s, drag.key.clone(), op, &target.snapshot, w, cx);
                }
            }))
    }
}
