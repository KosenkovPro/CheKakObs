use super::*;
use crate::mcp_session::digest_hex;
use crate::properties::type_label;
use gpui_component::checkbox::Checkbox;
use vault::properties::type_import::Preview;

#[derive(Clone)]
pub(crate) struct Plan {
    pub(crate) preview: Preview,
    session: Arc<()>,
    source: String,
    pub(super) offset: usize,
}
pub(super) const PAGE: usize = 20;
impl Plan {
    pub(crate) fn build(d: &Desk, source: &str) -> Result<Self, &'static str> {
        Ok(Self {
            preview: Preview::parse(&d.workspace, source)?,
            session: d.vault_session.clone(),
            source: digest_hex(source),
            offset: 0,
        })
    }
    pub(crate) fn token(&self) -> String {
        digest_hex(&format!(
            "types/{:p}/{}/{:?}",
            Arc::as_ptr(&self.session),
            self.source,
            self.preview
        ))
    }
    pub(crate) fn apply(&self, d: &mut Desk, cx: &mut Context<Desk>) -> vault::Result<()> {
        if !Arc::ptr_eq(&self.session, &d.vault_session) {
            return Err(d
                .appearance
                .language
                .text("Хранилище изменилось.", "Vault changed.")
                .into());
        }
        d.import_property_types(&self.preview, cx)
    }
}

impl Preferences {
    pub(super) fn type_import_panel(&self, bg: Rgba, muted: Rgba, cx: &Context<Self>) -> Div {
        let l = self.language;
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .py_2()
            .border_b_1()
            .border_color(bg);
        let button = |id: &'static str, title: String| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(title.clone())
                .tab_index(0)
                .cursor_pointer()
                .rounded_md()
                .bg(bg)
                .px_2()
                .py_1()
                .child(title)
        };
        let Some(plan) = &self.type_import else {
            return panel.child(button("paste-types",l.text("Импортировать types.json из буфера обмена…","Import types.json from clipboard…").into())
                .on_click(cx.listener(|s,_,_,cx|{
                    let Some(owner)=s.desk.upgrade() else{return};
                    let d=owner.read(cx);
                    if !Arc::ptr_eq(&s.vault_session,&d.vault_session){return}
                    let input=cx.read_from_clipboard().and_then(|i|i.text()).unwrap_or_default();
                    match Plan::build(d,&input){
                        Ok(plan)=>{s.type_import=Some(plan);s.error.clear();}
                        Err(_)=>s.error=s.language.text("Нужен types.json до 64 КиБ и 512 имён без повторов, включая различия только в регистре.","Supply types.json up to 64 KiB with at most 512 names unique ignoring case.").into(),
                    }
                    cx.notify();
                }))).child(div().text_xs().text_color(muted).child(l.text("Перенос типов новых свойств из Obsidian без изменения заметок.","Import default property types from Obsidian without modifying notes.")));
        };
        let count = plan.preview.count();
        let total = plan.preview.0.len();
        let token = plan.token();
        let start = plan.offset;
        let end = (start + PAGE).min(total);
        panel = panel.child(div().child(format!(
            "{} · {count} / {total}",
            l.text(
                "Выбрано типов для новых свойств",
                "Selected defaults for new properties"
            )
        )));
        let mut controls = div().flex().flex_wrap().gap_2();
        for (id, label, select) in [
            ("types-all", l.text("Выбрать все", "Select all"), true),
            ("types-none", l.text("Снять выбор", "Select none"), false),
        ] {
            controls = controls.child(button(id, label.into()).on_click(cx.listener(
                move |s, _, _, cx| {
                    if let Some(plan) = &mut s.type_import {
                        for r in &mut plan.preview.0 {
                            r.selected = select && r.selectable();
                        }
                        cx.notify();
                    }
                },
            )));
        }
        if total > PAGE {
            for (id, label, offset) in [
                ("types-prev", "←", start.checked_sub(PAGE)),
                ("types-next", "→", (end < total).then_some(end)),
            ] {
                if let Some(offset) = offset {
                    controls = controls.child(button(id, label.into()).on_click(cx.listener(
                        move |s, _, _, cx| {
                            if let Some(plan) = &mut s.type_import {
                                plan.offset = offset;
                                cx.notify();
                            }
                        },
                    )));
                }
            }
            controls = controls.child(format!("{}–{end} / {total}", start + 1));
        }
        panel = panel.child(controls);
        for (i, row) in plan.preview.0.iter().enumerate().take(end).skip(start) {
            let before = row
                .before
                .map(|k| type_label(k, l))
                .unwrap_or(l.text("Авто", "Auto"));
            if !row.selectable() {
                let status = if row.after.is_some() {
                    before
                } else {
                    l.text("Имя или тип не поддерживается", "Unsupported name or type")
                };
                panel = panel.child(
                    div()
                        .text_color(muted)
                        .child(format!("{} · {status}", row.name)),
                );
                continue;
            }
            let expected = token.clone();
            let after = type_label(row.after.unwrap(), l);
            panel = panel.child(
                Checkbox::new(("type-import", i))
                    .checked(row.selected)
                    .label(format!("{} · {before} → {after}", row.name))
                    .on_click(cx.listener(move |s, checked: &bool, _, cx| {
                        if let Some(plan) = &mut s.type_import
                            && plan.offset == start
                            && plan.token() == expected
                        {
                            plan.preview.0[i].selected = *checked;
                            cx.notify();
                        }
                    })),
            );
        }
        let mut footer = div().flex().gap_2().child(
            button("cancel-types", l.text("Отмена", "Cancel").into()).on_click(cx.listener(
                |s, _, _, cx| {
                    s.cancel_review("propertyTypes");
                    cx.notify();
                },
            )),
        );
        if count > 0 {
            footer = footer.child(
                button(
                    "apply-types",
                    format!("{} · {count}", l.text("Применить", "Apply")),
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    let Some(plan) = &s.type_import else { return };
                    if plan.token() != token {
                        return;
                    }
                    let Some(owner) = s.desk.upgrade() else {
                        return;
                    };
                    match owner.update(cx, |d, cx| plan.apply(d, cx)) {
                        Ok(()) => {
                            s.type_import = None;
                            s.error.clear();
                        }
                        Err(e) => s.error = e,
                    }
                    s.body_scroll.set_offset(Point::default());
                    cx.notify();
                })),
            );
        }
        panel.child(footer)
    }
}
