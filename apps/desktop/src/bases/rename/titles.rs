use super::*;
use std::collections::BTreeMap;
use vault::bases::Columns;

pub(in crate::bases) struct Active {
    pub key: String,
    pub input: Entity<InputState>,
    pub focus: FocusHandle,
}
#[derive(Default)]
pub(in crate::bases) struct Editor {
    pub changes: BTreeMap<String, String>,
    pub active: Option<Active>,
}
impl Editor {
    pub fn finish(&mut self, cols: &mut Columns, apply: bool, cx: &App) -> vault::Result<()> {
        let Some(active) = self.active.as_ref() else {
            return Ok(());
        };
        if apply {
            let key = &active.key;
            let name = active.input.read(cx).value().trim().to_owned();
            if name.chars().count()>128 || name.chars().any(|c|c.is_control()||matches!(c,'\u{2028}'|'\u{2029}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')){
                return Err("Подпись должна занимать одну строку до 128 символов".into());
            }
            let display = if name.is_empty() {
                Columns::default_title(key).to_owned()
            } else {
                name.clone()
            };
            cols.titles.insert(key.clone(), display);
            if cols.custom_titles.get(key).map(String::as_str)
                == (!name.is_empty()).then_some(name.as_str())
            {
                self.changes.remove(key);
            } else {
                self.changes.insert(key.clone(), name);
            }
        }
        self.active = None;
        Ok(())
    }

    pub fn begin(&mut self, cols: &Columns, key: String, w: &mut Window, cx: &mut Context<Desk>) {
        let initial = self
            .changes
            .get(&key)
            .or_else(|| cols.custom_titles.get(&key))
            .cloned()
            .unwrap_or_default();
        let fallback = Columns::default_title(&key).to_owned();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(initial)
                .placeholder(fallback)
        });
        input.update(cx, |field, cx| field.focus(w, cx));
        self.active = Some(Active {
            key,
            focus: input.read(cx).focus_handle(cx),
            input,
        });
    }
    pub fn composing(&self, cx: &App) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.input.read(cx).is_composing())
    }
    pub fn signature(&self, cols: &Columns, query: &str, cx: &App) -> SharedString {
        let pending = self
            .active
            .as_ref()
            .map(|a| (&a.key, a.input.read(cx).value().to_string()));
        serde_json::json!({"order":cols.order,"displayNames":self.changes,"pending":pending,"query":query}).to_string().into()
    }
}
impl Desk {
    pub(super) fn finish_title(
        &mut self,
        stage: &Arc<()>,
        apply: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.base.as_mut().and_then(|v| v.edit.as_mut()) else {
            return;
        };
        if edit.plan.is_some() || !Arc::ptr_eq(stage, &edit.stage) || edit.composing(cx) {
            return;
        }
        let (Some(t), Some(cols)) = (&mut edit.titles, &mut edit.columns) else {
            return;
        };
        if let Err(message) = t.finish(cols, apply, cx) {
            edit.error = Some(message);
            cx.notify();
            return;
        }
        edit.error = None;
        edit.stage = Arc::new(());
        edit.input.update(cx, |field, cx| field.focus(w, cx));
        cx.notify()
    }
    pub(super) fn title_form(&self, edit: &Edit, active: &Active, cx: &Context<Self>) -> Div {
        let button = |id: usize, text: &'static str, apply: bool| {
            let stage = edit.stage.clone();
            let tint = self.selected();
            div()
                .id(("title-action", id))
                .role(Role::Button)
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(move |d| d.bg(tint))
                .child(text)
                .on_click(cx.listener(move |s, _, w, cx| s.finish_title(&stage, apply, w, cx)))
        };
        let input = active.input.clone();
        let tint = self.selected();
        let key = &active.key;
        div().flex().flex_col().gap_2()
            .child(format!("Подпись свойства · {key}"))
            .child(format!("По умолчанию · {}",Columns::default_title(key)))
            .child(Input::new(&active.input))
            .child("Подпись изменится во всех представлениях этой базы. Имя свойства в заметках и ключи в формулах сохранятся.")
            .child("Enter применит подпись к черновику. Для сброса оставьте поле пустым.")
            .child(div().flex().flex_wrap().gap_1()
                .child(button(0,"Отмена",false))
                .child(div().id("reset-property-title").role(Role::Button).cursor_pointer().px_3().py_1().rounded_md().hover(move|d|d.bg(tint)).child("По умолчанию")
                    .on_click(cx.listener(move|s,_,w,cx|{
                        if let Some(e)=s.base.as_mut().and_then(|v|v.edit.as_mut())
                        && e.titles.as_ref().and_then(|t|t.active.as_ref()).is_some_and(|a|a.input==input)
                        && !e.composing(cx){
                            e.error=None;
                            input.update(cx,|field,cx|{field.set_value("",w,cx);field.focus(w,cx);});
                            cx.notify()
                        }
                    })))
                .child(button(1,"Применить",true)))
    }
}
