use super::*;
use serde_json::{Value, json};
use vault::bases::Filters;

pub(in crate::bases) struct Editor {
    pub data: Filters,
    common: bool,
    selected: Vec<usize>,
}
#[derive(Clone)]
pub(in crate::bases) enum Op {
    Scope(bool),
    Select(Vec<usize>),
    Edit,
    Set,
    And,
    Or,
    Negate,
    Delete,
    Reset,
}
fn group(node: &Value) -> Option<(&str, &Vec<Value>)> {
    let (key, args) = node.as_object()?.iter().next()?;
    Some((key, args.as_array()?))
}
fn at<'a>(mut node: &'a mut Value, path: &[usize]) -> Option<&'a mut Value> {
    for &i in path {
        node = node
            .as_object_mut()?
            .values_mut()
            .next()?
            .as_array_mut()?
            .get_mut(i)?;
    }
    Some(node)
}
fn remove(root: &mut Value, path: &[usize]) {
    if let Some((&last, parent)) = path.split_last() {
        if let Some(args) = at(root, parent)
            .and_then(Value::as_object_mut)
            .and_then(|m| m.values_mut().next())
            .and_then(Value::as_array_mut)
            && last < args.len()
        {
            args.remove(last);
            if args.is_empty() {
                remove(root, parent)
            }
        }
    } else {
        *root = Value::Null
    }
}
fn rows(node: &Value, path: &mut Vec<usize>, out: &mut Vec<(Vec<usize>, String)>) {
    if out.len() > 256 {
        return;
    }
    let label = if let Some((op, _)) = group(node) {
        match op {
            "and" => "И",
            "or" => "ИЛИ",
            _ => "НЕ",
        }
        .to_owned()
    } else {
        node.as_str().unwrap_or("Без условий").to_owned()
    };
    out.push((path.clone(), label));
    if let Some((_, args)) = group(node) {
        for (i, arg) in args.iter().enumerate() {
            path.push(i);
            rows(arg, path, out);
            path.pop();
            if out.len() > 256 {
                break;
            }
        }
    }
}
impl Editor {
    pub fn new(data: Filters) -> Self {
        Self {
            data,
            common: false,
            selected: vec![],
        }
    }
    fn root(&self) -> &Value {
        if self.common {
            &self.data.common
        } else {
            &self.data.local
        }
    }
    pub fn apply(&mut self, op: Op, input: &str) -> vault::Result<Option<String>> {
        if !input.trim().is_empty() && matches!(op,Op::Scope(scope) if scope!=self.common) {
            return Err(
                "Примените введённое выражение или очистите поле перед сменой раздела".into(),
            );
        }
        let mut next = self.root().clone();
        let node = at(&mut next, &self.selected).ok_or("Выберите условие")?;
        match op {
            Op::Scope(common) => {
                self.common = common;
                self.selected.clear();
                return Ok(None);
            }
            Op::Select(path) => {
                self.selected = path;
                return Ok(None);
            }
            Op::Edit => {
                if !input.is_empty() {
                    return Err("Сначала примените или очистите введённое условие".into());
                }
                let value = node
                    .as_str()
                    .ok_or("Сначала выберите строку с выражением")?;
                return Ok(Some(value.to_owned()));
            }
            Op::Reset => next = Value::Null,
            Op::Delete => remove(&mut next, &self.selected),
            Op::Negate => {
                if node.is_null() {
                    return Err("Сначала добавьте условие".into());
                }
                if let Some(("not", args)) = group(node) {
                    *node = args.first().ok_or("Нет условия для отрицания")?.clone()
                } else {
                    *node = json!({"not":[node.take()]})
                }
            }
            Op::And | Op::Or | Op::Set => {
                let value = input.trim();
                if value.is_empty() {
                    return Err("Введите выражение фильтра".into());
                }
                let value = Value::String(value.to_owned());
                if node.is_null() || matches!(op, Op::Set) {
                    if node.is_object() {
                        return Err("Для замены выберите отдельное выражение".into());
                    }
                    *node = value;
                } else {
                    let key = if matches!(op, Op::And) { "and" } else { "or" };
                    if let Some(args) = node.get_mut(key).and_then(Value::as_array_mut) {
                        args.push(value)
                    } else {
                        *node = json!({(key):[node.take(),value]})
                    }
                }
            }
        }
        let mut flat = vec![];
        rows(&next, &mut vec![], &mut flat);
        if flat.len() > 256 || flat.iter().any(|(path, _)| path.len() > 20) {
            return Err("Слишком много условий или уровней вложенности".into());
        }
        self.data.validate(&next)?;
        if self.common {
            self.data.common = next
        } else {
            self.data.local = next
        }
        self.selected.clear();
        Ok(matches!(op, Op::And | Op::Or | Op::Set).then(String::new))
    }
}
impl Desk {
    fn filter_action(&mut self, stage: &Arc<()>, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.base.as_mut().and_then(|v| v.edit.as_mut()) else {
            return;
        };
        if !Arc::ptr_eq(stage, &edit.stage)
            || edit.plan.is_some()
            || edit.input.read(cx).is_composing()
        {
            return;
        }
        let Some(editor) = &mut edit.filters else {
            return;
        };
        let input = edit.input.read(cx).value();
        match editor.apply(op, &input) {
            Ok(next) => {
                edit.error = None;
                edit.stage = Arc::new(());
                edit.input.update(cx, |field, cx| {
                    if let Some(text) = next {
                        field.set_value(text, w, cx);
                    }
                    field.focus(w, cx);
                });
            }
            Err(message) => edit.error = Some(message),
        }
        cx.notify();
    }
    pub(super) fn filters_form(&self, edit: &Edit, editor: &Editor, cx: &Context<Self>) -> Div {
        let stage = edit.stage.clone();
        self.filter_controls(editor, cx, move |s, op, w, cx| {
            s.filter_action(&stage, op, w, cx)
        })
    }
    pub(in crate::bases) fn filter_controls(
        &self,
        editor: &Editor,
        cx: &Context<Self>,
        handler: impl Fn(&mut Desk, Op, &mut Window, &mut Context<Desk>) + Clone + 'static,
    ) -> Div {
        let tint = self.selected();
        let action = |id: usize, label: String, active: bool, op: Op| {
            let handle = handler.clone();
            div()
                .id(("base-filter", id))
                .role(Role::Button)
                .aria_label(label.clone())
                .rounded_md()
                .px_2()
                .py_1()
                .cursor_pointer()
                .hover(move |d| d.bg(tint))
                .when(active, |d| d.bg(tint))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    handle(s, op.clone(), w, cx)
                }))
        };
        let mut flat = Vec::new();
        rows(editor.root(), &mut vec![], &mut flat);
        let mut tree = div()
            .id("base-filter-tree")
            .flex_1()
            .min_h_0()
            .overflow_scroll();
        if flat.len() > 256 {
            tree = tree.child("Слишком большой фильтр. Показаны первые 256 строк.");
        }
        for (i, (path, label)) in flat.into_iter().take(256).enumerate() {
            tree = tree.child(div().pl(px(path.len() as f32 * 16.)).child(action(
                100 + i,
                label,
                editor.selected == path,
                Op::Select(path),
            )));
        }
        let mut tools = div().flex().flex_wrap().gap_1();
        for (i, (label, op)) in [
            ("Вставить в поле", Op::Edit),
            ("Применить", Op::Set),
            ("+ И", Op::And),
            ("+ ИЛИ", Op::Or),
            ("НЕ", Op::Negate),
            ("Убрать выбранное", Op::Delete),
            ("Очистить раздел", Op::Reset),
        ]
        .into_iter()
        .enumerate()
        {
            tools = tools.child(action(i, label.into(), false, op));
        }
        div().flex().flex_col().flex_1().min_h_0().gap_2()
            .child(div().flex().flex_wrap().gap_1()
                .child(action(10,"Текущее представление".into(),!editor.common,Op::Scope(false)))
                .child(action(11,"Все представления".into(),editor.common,Op::Scope(true))))
            .child("Выберите строку в дереве. «Применить» заменяет выражение, «+ И» и «+ ИЛИ» добавляют к выбранному условию.")
            .child(tools).child(tree)
            .child("Строка должна пройти оба фильтра. Изменения обоих разделов сохранятся вместе.")
    }
}
