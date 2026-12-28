use super::*;
use gpui_component::checkbox::Checkbox;
use hotkeys::import::Plan;

#[derive(Clone, Copy)]
enum Pick {
    Merge(bool),
    All(bool),
    Row(usize, bool),
}

impl Preferences {
    pub(super) fn import_button(&self, bg: Rgba, cx: &Context<Self>) -> impl IntoElement + use<> {
        div().id("paste-hotkeys").rounded_md().px_2().py_1().mb_3().bg(bg).cursor_pointer()
            .child(self.language.text("Импортировать hotkeys.json из буфера обмена…","Import hotkeys.json from clipboard…"))
            .on_click(cx.listener(|s,_,_,cx|{
                s.capture=None;
                s.transfer=None;
                s.chord_filter=None;
                s.filter=0;
                let Some(desk)=s.desk.upgrade() else{return};
                if !Arc::ptr_eq(&s.vault_session,&desk.read(cx).vault_session){return}
                let text=cx.read_from_clipboard().and_then(|c|c.text()).unwrap_or_default();
                match Plan::build(desk.read(cx),&text,false,None){
                    Ok(plan)=>{
                        s.shortcut_import=Some((text,plan));
                        s.error.clear();
                        s.body_scroll.set_offset(Point::default());
                    }
                    Err(_)=>s.error=s.language.text("Скопируйте содержимое hotkeys.json. Максимум 64 КиБ и 512 команд без повторов.","Copy the contents of hotkeys.json first. Limit 64 KiB and 512 unique commands.").into(),
                }
                cx.notify();
            }))
    }

    fn revise_import(&mut self, expected: &str, action: Pick, cx: &mut Context<Self>) {
        let Some((source, plan)) = &mut self.shortcut_import else {
            return;
        };
        if plan.token != expected {
            return;
        }
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        let d = desk.read(cx);
        if !plan.current(d, source) {
            self.error = self
                .language
                .text(
                    "Назначения изменились. Откройте импорт заново.",
                    "Bindings changed. Open the import again.",
                )
                .into();
            self.body_scroll.set_offset(Point::default());
            cx.notify();
            return;
        }
        let mut merge = plan.merge;
        let mut selected = plan.selected.clone();
        let mut all = false;
        match action {
            Pick::Merge(value) => merge = value,
            Pick::All(true) => all = true,
            Pick::All(false) => selected.clear(),
            Pick::Row(i, value) => {
                let Some(row) = plan.rows.get(i) else { return };
                if value {
                    selected.insert(row.source.clone());
                } else {
                    selected.remove(&row.source);
                }
            }
        }
        if let Ok(next) = Plan::build(d, source, merge, (!all).then_some(&selected)) {
            *plan = next;
            self.error.clear();
            cx.notify();
        }
    }

    pub(super) fn import_review(&self, bg: Rgba, muted: Rgba, cx: &Context<Self>) -> Div {
        let lang = self.language;
        let Some((_, plan)) = &self.shortcut_import else {
            return div();
        };
        let count = plan.count();
        let cancel = |id| {
            div()
                .id(id)
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .bg(bg)
                .child(lang.text("Отмена", "Cancel"))
                .on_click(cx.listener(|s, _, _, cx| {
                    s.shortcut_import = None;
                    s.error.clear();
                    s.body_scroll.set_offset(Point::default());
                    cx.notify();
                }))
        };
        let token = plan.token.clone();
        let mut controls = div().flex().flex_wrap().gap_2().items_center();
        for (i, (value, label)) in [
            (true, lang.text("Выбрать все", "Select all")),
            (false, lang.text("Снять выбор", "Deselect all")),
        ]
        .into_iter()
        .enumerate()
        {
            let expected = token.clone();
            controls = controls.child(
                div()
                    .id(("shortcut-bulk", i))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(bg)
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.revise_import(&expected, Pick::All(value), cx)
                    })),
            );
        }
        let mut list = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(format!(
                        "{} · {count}",
                        lang.text("Изменения сочетаний", "Hotkey changes")
                    ))
                    .child(cancel("cancel-hotkeys")),
            )
            .child(
                Checkbox::new("shortcut-merge")
                    .checked(plan.merge)
                    .label(lang.text("Добавить к текущим сочетаниям", "Add to existing hotkeys"))
                    .on_click(cx.listener(move |s, value: &bool, _, cx| {
                        s.revise_import(&token, Pick::Merge(*value), cx)
                    })),
            )
            .child(div().text_xs().text_color(muted).child(if plan.merge {
                lang.text(
                    "Текущие сочетания сохранятся. Пустые списки ничего не изменят.",
                    "Keeps existing hotkeys. Empty lists leave them unchanged.",
                )
            } else {
                lang.text(
                    "Сочетания выбранных команд будут заменены. Пустой список снимает назначение.",
                    "Replace hotkeys for selected commands. Empty lists clear bindings.",
                )
            }))
            .child(controls)
            .child(div().text_xs().text_color(muted).child(format!(
                "{} {} · {} {} · {} {}",
                lang.text("Выбрано", "Selected"),
                plan.selected.len(),
                lang.text("Конфликтов", "Conflicts"),
                plan.conflict_count(),
                lang.text("Снятие всех клавиш", "Cleared bindings"),
                plan.cleared_count()
            )));
        let keys = |keys: &[String]| {
            if keys.is_empty() {
                lang.text("Не назначено", "Unassigned").to_owned()
            } else {
                hotkeys::display_keys(keys)
            }
        };
        for (i, r) in plan.rows.iter().enumerate() {
            let label = match r.status {
                "excluded" => format!(
                    "{} · {}",
                    lang.text("Исключено", "Excluded"),
                    keys(&r.after)
                ),
                "change" => format!("{} → {}", keys(&r.before), keys(&r.after)),
                "unchanged" => lang.text("Без изменений", "Unchanged").to_owned(),
                "conflict" => format!(
                    "{} · {}",
                    lang.text("Пропуск, конфликт", "Skipped, conflict"),
                    keys(&r.after)
                ),
                "reserved" => lang
                    .text(
                        "Пропуск, сочетание зарезервировано",
                        "Skipped, reserved shortcut",
                    )
                    .to_owned(),
                "unknown" => lang
                    .text("Пропуск, неизвестная команда", "Skipped, unknown command")
                    .to_owned(),
                _ => lang
                    .text(
                        "Пропуск, неподдерживаемое сочетание",
                        "Skipped, unsupported shortcut",
                    )
                    .to_owned(),
            };
            let mut row = div().py_2().border_b_1().border_color(bg);
            if let Some(cmd) = r.command {
                if matches!(r.status, "change" | "excluded" | "unchanged" | "conflict") {
                    let expected = plan.token.clone();
                    row = row.child(
                        Checkbox::new(("shortcut-pick", i))
                            .label(cmd.title_in(lang))
                            .checked(plan.selected.contains(&r.source))
                            .on_click(cx.listener(move |s, value: &bool, _, cx| {
                                s.revise_import(&expected, Pick::Row(i, *value), cx)
                            })),
                    );
                } else {
                    row = row.child(div().child(cmd.title_in(lang)))
                }
            }
            let mut owners = std::collections::BTreeMap::new();
            for conflict in &r.conflicts {
                let owner = match &conflict.owner {
                    hotkeys::Binding::Command(c) => c.title_in(lang).to_owned(),
                    hotkeys::Binding::Layout(name) => {
                        format!("{} «{name}»", lang.text("Раскладка", "Workspace"))
                    }
                };
                owners
                    .entry((&conflict.chord, conflict.proposed))
                    .or_insert_with(Vec::new)
                    .push(owner);
            }
            for ((chord, proposed), names) in owners {
                let origin = if proposed {
                    lang.text("в импорте", "in import")
                } else {
                    lang.text("назначено", "assigned")
                };
                row = row.child(div().text_xs().child(format!(
                    "{} · {origin} · {}",
                    hotkeys::display_chord(chord),
                    names.join(", ")
                )));
            }
            list = list.child(
                row.child(div().text_xs().text_color(muted).child(r.source.clone()))
                    .child(div().child(label)),
            );
        }
        let mut buttons = div().flex().gap_2().child(cancel("cancel-hotkeys-bottom"));
        if count > 0 {
            let token = plan.token.clone();
            buttons=buttons.child(div().id("commit-hotkeys").cursor_pointer().rounded_md().px_2().py_1().bg(bg)
                .child(format!("{} · {count}",lang.text("Применить изменения","Apply changes")))
                .on_click(cx.listener(move|s,_,_,cx|{
                    let Some((source,plan))=&s.shortcut_import else{return};
                    if plan.token!=token{return}
                    let Some(desk)=s.desk.upgrade() else{return};
                    if desk.update(cx,|d,cx|plan.commit(d,source,cx)).is_ok(){
                        s.shortcut_import=None;
                        s.filter=2;
                        s.error.clear();
                    }else{
                        s.error=s.language.text("Назначения не сохранены. Проверьте хранилище и заново откройте импорт.","Hotkeys were not saved. Check the vault and preview again.").into();
                    }
                    s.body_scroll.set_offset(Point::default());
                    cx.notify();
                })));
        }
        list.child(buttons)
    }
}
