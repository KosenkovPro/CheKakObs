use super::*;
use gpui_component::checkbox::Checkbox;
use hotkeys::import::Plan;

#[derive(Clone, Copy)]
enum Pick {
    Merge(bool),
    All(bool),
    Row(usize, bool),
    Key(usize, usize, bool),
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
        match action {
            Pick::Key(i, j, value) => {
                let Some(chord) = plan.rows.get(i).and_then(|r| r.accepted.get(j)).cloned() else {
                    return;
                };
                if plan.select_key(d, source, i, &chord, value).is_err() {
                    self.error = self
                        .language
                        .text(
                            "Оставьте хотя бы одно сочетание или снимите выбор с команды.",
                            "Keep at least one shortcut or deselect the command.",
                        )
                        .into();
                } else {
                    self.error.clear();
                }
                cx.notify();
                return;
            }
            Pick::Merge(value) => merge = value,
            Pick::All(value) => selected = plan.bulk_selection(value),
            Pick::Row(i, value) => {
                let Some(row) = plan.rows.get(i) else { return };
                if value {
                    selected.insert(row.source.clone());
                } else {
                    selected.remove(&row.source);
                }
            }
        }
        if let Ok(next) = Plan::mapped(
            d,
            source,
            merge,
            Some(&selected),
            &plan.mappings,
            &plan.omitted,
        ) {
            *plan = next;
            self.error.clear();
            cx.notify();
        }
    }

    fn map_import(
        &mut self,
        expected: &str,
        index: usize,
        target: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.mapping_query.read(cx).is_composing() {
            return;
        }
        let Some((source, plan)) = &mut self.shortcut_import else {
            return;
        };
        if plan.token != expected || (target.is_some() && plan.picker != Some(index)) {
            return;
        }
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        if plan.assign(desk.read(cx), source, index, target).is_err() {
            self.error = self
                .language
                .text(
                    "Проверьте соответствие и откройте импорт заново.",
                    "Check the mapping and reopen the import.",
                )
                .into();
        } else {
            self.error.clear();
        }
        self.body_scroll.set_offset(Point::default());
        cx.notify();
    }

    pub(super) fn import_review(&self, bg: Rgba, muted: Rgba, cx: &Context<Self>) -> Div {
        let lang = self.language;
        let Some((_, plan)) = &self.shortcut_import else {
            return div();
        };
        let desk = self.desk.upgrade();
        let disabled = |cmd: hotkeys::Command| {
            let module = cmd
                .action()
                .disabled_module(&desk.as_ref()?.read(cx).workspace)?;
            Some(format!(
                "{} · {}",
                lang.text("Модуль выключен", "Module disabled"),
                module.title(lang)
            ))
        };
        if let Some(index) = plan.picker
            && let Some(row) = plan.rows.get(index)
        {
            let query = self.mapping_query.read(cx).value().trim().to_lowercase();
            let occupied = plan
                .rows
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .filter_map(|(_, r)| r.command.map(|cmd| cmd.id))
                .collect::<std::collections::BTreeSet<_>>();
            let mut list = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .id("map-back")
                        .cursor_pointer()
                        .text_color(muted)
                        .child(lang.text("‹ К импорту", "‹ Back to import"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if s.mapping_query.read(cx).is_composing() {
                                return;
                            }
                            if let Some((_, plan)) = &mut s.shortcut_import {
                                plan.picker = None;
                            }
                            cx.notify();
                        })),
                )
                .child(row.source.clone())
                .child(lang.text(
                    "Выберите встроенную команду. Уже сопоставленные команды скрыты.",
                    "Choose a built-in command. Commands already in the import are hidden.",
                ))
                .child(Input::new(&self.mapping_query).cleanable(true));
            let mut matched = 0;
            for (i, &cmd) in hotkeys::COMMANDS.iter().enumerate() {
                if occupied.contains(cmd.id) {
                    continue;
                }
                let text = format!(
                    "{} {} {}",
                    cmd.id,
                    cmd.title_in(vault::UiLanguage::Ru),
                    cmd.title_in(vault::UiLanguage::En)
                )
                .to_lowercase();
                if !query.split_whitespace().all(|word| text.contains(word)) {
                    continue;
                }
                matched += 1;
                if matched > 50 {
                    break;
                }
                let token = plan.token.clone();
                list = list.child(
                    div()
                        .id(("map-command", i))
                        .cursor_pointer()
                        .rounded_md()
                        .py_1()
                        .px_2()
                        .hover(move |d| d.bg(bg))
                        .child(cmd.title_in(lang))
                        .child(div().text_xs().text_color(muted).child(cmd.id))
                        .when_some(disabled(cmd), |d, label| {
                            d.child(div().text_xs().text_color(muted).child(label))
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.map_import(&token, index, Some(cmd.id), cx)
                        })),
                );
            }
            if matched == 0 {
                list = list.child(lang.text("Нет совпадений", "No matches"));
            }
            if matched > 50 {
                list = list.child(lang.text(
                    "Показано 50 команд. Уточните поиск.",
                    "Showing 50 commands. Refine the search.",
                ));
            }
            return list;
        }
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
                    s.cancel_review("hotkeys");
                    cx.notify();
                }))
        };
        let token = plan.token.clone();
        let mut controls = div().flex().flex_wrap().gap_2().items_center();
        for (i, (value, label)) in [
            (
                true,
                if plan.rows.iter().any(|r| r.partial()) {
                    lang.text(
                        "Выбрать полностью поддерживаемые",
                        "Select fully supported rows",
                    )
                } else {
                    lang.text("Выбрать все", "Select all")
                },
            ),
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
                "partial" => format!(
                    "{} · {} → {}",
                    lang.text("Выберите для добавления", "Select to add"),
                    keys(&r.before),
                    keys(&r.after)
                ),
                "excluded" => format!(
                    "{} · {}",
                    lang.text("Исключено", "Excluded"),
                    keys(&r.after)
                ),
                "change" => format!("{} → {}", keys(&r.before), keys(&r.after)),
                "unchanged" => lang.text("Без изменений", "Unchanged").to_owned(),
                "aliasConflict" => format!(
                    "{} · {}",
                    lang.text(
                        "Оставьте один вариант команды",
                        "Select one binding set for this command"
                    ),
                    keys(&r.after)
                ),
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
                if r.selectable() {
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
                if let Some(label) = disabled(cmd) {
                    row = row.child(div().text_xs().text_color(muted).child(label));
                }
            }
            let numbered = || {
                r.accepted
                    .iter()
                    .map(|key| r.numbered_key(key))
                    .collect::<Vec<_>>()
                    .join(" · ")
            };
            if r.selectable() && !r.partial() && r.accepted.len() == 1 {
                row = row.child(div().text_sm().child(numbered()));
            }
            if plan.can_map(r) {
                let manual = plan.mappings.contains_key(&r.source);
                let token = plan.token.clone();
                let mut options = div().flex().items_center().gap_2().child(
                    div()
                        .id(("pick-map", i))
                        .cursor_pointer()
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .bg(bg)
                        .child(if manual {
                            lang.text("Сменить команду", "Change command")
                        } else {
                            lang.text("Выбрать аналог…", "Choose command…")
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let Some((_, plan)) = &mut s.shortcut_import else {
                                return;
                            };
                            if plan.token != token {
                                return;
                            }
                            plan.picker = Some(i);
                            s.mapping_query.update(cx, |field, cx| {
                                field.set_value("", w, cx);
                                field.focus(w, cx);
                            });
                            s.body_scroll.set_offset(Point::default());
                            cx.notify();
                        })),
                );
                if manual {
                    let token = plan.token.clone();
                    options = options.child(
                        div()
                            .id(("clear-map", i))
                            .cursor_pointer()
                            .child(lang.text("Снять соответствие", "Remove mapping"))
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.map_import(&token, i, None, cx)),
                            ),
                    );
                } else if !r.partial() {
                    options = options.child(numbered());
                }
                row = row.child(options);
            }
            if r.partial() {
                row = row.child(div().text_sm().child(format!(
                    "{} · {}",
                    lang.text(
                        "Можно добавить, сохранив текущие сочетания",
                        "Can add while keeping current hotkeys"
                    ),
                    numbered()
                )));
            }
            if r.selectable() && r.accepted.len() > 1 {
                let omitted = plan.omitted.get(&r.source);
                let mut choices = div().flex().flex_wrap().gap_2();
                for (j, key) in r.accepted.iter().enumerate() {
                    let expected = plan.token.clone();
                    choices = choices.child(
                        Checkbox::new(("shortcut-key", i * 16 + j))
                            .label(r.numbered_key(key))
                            .checked(!omitted.is_some_and(|set| set.contains(key)))
                            .on_click(cx.listener(move |s, value: &bool, _, cx| {
                                s.revise_import(&expected, Pick::Key(i, j, *value), cx)
                            })),
                    );
                }
                row = row.child(choices);
                if omitted.is_some() && !plan.merge && !r.partial() {
                    row = row.child(div().text_xs().text_color(muted).child(lang.text(
                        "Выбрана часть сочетаний. Текущие назначения сохранятся.",
                        "Only some shortcuts are included. Current bindings will be kept.",
                    )));
                }
            }
            for problem in &r.problems {
                let reason = match problem.reason {
                    "reserved" => lang.text("Сочетание зарезервировано", "Reserved shortcut"),
                    "systemCommand" => lang.text(
                        "Системное сочетание Command в macOS. Для Control укажите Ctrl явно.",
                        "macOS reserves this Command shortcut. Specify Ctrl for physical Control.",
                    ),
                    "duplicateModifier" => lang.text("Повтор модификатора", "Duplicate modifier"),
                    "unsupportedModifier" => {
                        lang.text("Неизвестный модификатор", "Unsupported modifier")
                    }
                    "tooMany" => lang.text("Максимум 16 сочетаний", "At most 16 shortcuts"),
                    "invalidEntry" => lang.text("Неверный формат записи", "Invalid entry"),
                    _ => lang.text(
                        "Клавиша или комбинация не поддерживается",
                        "Unsupported key or combination",
                    ),
                };
                let detail = match (problem.index, problem.last_index) {
                    (Some(first), Some(last)) => format!(
                        "№{}–№{} · {} · {reason}",
                        first + 1,
                        last + 1,
                        lang.text("Пропущен весь список", "Entire list skipped")
                    ),
                    (Some(i), None) if problem.reason == "reserved" => format!(
                        "№{} · {} · {reason}",
                        i + 1,
                        hotkeys::display_chord(
                            problem.normalized.as_deref().unwrap_or(&problem.input)
                        )
                    ),
                    (Some(i), None) if problem.input.is_empty() => format!("№{} · {reason}", i + 1),
                    (Some(i), None) => format!("№{} · {} · {reason}", i + 1, problem.input),
                    (None, _) => reason.to_owned(),
                };
                row = row.child(div().text_sm().child(detail));
            }
            let mut owners = std::collections::BTreeMap::new();
            for conflict in &r.conflicts {
                let owner = match &conflict.owner {
                    hotkeys::Binding::Command(c) => c.title_in(lang).to_owned(),
                    hotkeys::Binding::Package(id) => id.clone(),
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
                    r.numbered_key(chord),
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
