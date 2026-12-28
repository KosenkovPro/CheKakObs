use super::*;
use vault::journal_import::Section;

pub(super) fn journal_section(page: usize) -> Section {
    match page {
        7 => Section::Daily,
        8 => Section::Templates,
        9 => Section::Unique,
        10 => Section::Random,
        12 => Section::Composer,
        _ => unreachable!("not a journal form"),
    }
}

pub(super) fn date_languages(j: &vault::Journal) -> [vault::DateLocale; 3] {
    [j.daily_locale, j.template_locale, j.unique_locale]
}

impl Preferences {
    fn load_journal_fields(
        &mut self,
        page: usize,
        paste: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let lang = self.language;
        let owner = self.desk.upgrade().ok_or("Window closed")?;
        let desk = owner.read(cx);
        if !Arc::ptr_eq(&self.vault_session, &desk.vault_session)
            || journal_range(page).any(|i| self.fields[i].read(cx).is_composing())
        {
            return Err(lang.text(
                "Проверьте хранилище и завершите ввод.",
                "Check the vault and finish typing.",
            ));
        }
        let current = desk.workspace.journal.clone();
        let base = journal_fields(&current);
        let slot = page - 7;
        let saved = date_languages(&current)[slot];
        let next = if paste {
            if self.edited(&current, page, cx) != current
                || journal_range(page).any(|i| self.journal_base[i] != base[i])
                || (page == 7 && self.saved_autorun != current.autorun)
                || self.saved_locales[slot] != saved
            {
                return Err(lang.text(
                    "Сначала сохраните изменения или верните сохранённые значения.",
                    "Save or reset the current draft first.",
                ));
            }
            let source = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .unwrap_or_default();
            let draft = journal_section(page)
                .draft(&current, &source)
                .map_err(|_| {
                    lang.text(
                        "Проверьте JSON, типы полей и размер до 64 КиБ.",
                        "Check JSON, field types and the 64 KiB limit.",
                    )
                })?;
            if draft.supplied == 0 {
                return Err(lang.text(
                    "Нет подходящих полей для этого раздела.",
                    "No matching fields for this section.",
                ));
            }
            draft.journal
        } else {
            current.clone()
        };
        let values = journal_fields(&next);
        for i in journal_range(page) {
            self.journal_base[i] = base[i].to_owned();
            if self.fields[i].read(cx).value().as_str() != values[i] {
                self.fields[i].update(cx, |field, cx| field.set_value(values[i].to_owned(), w, cx));
            }
        }
        if page == 7 {
            self.saved_autorun = current.autorun;
            self.daily_autorun = next.autorun;
        }
        self.saved_locales[slot] = saved;
        self.journal_locales[slot] = date_languages(&next)[slot];
        self.suggestions = None;
        Ok(())
    }

    pub(super) fn daily_startup_row(&self, desk: &Desk, muted: Rgba, cx: &Context<Self>) -> Div {
        use gpui_component::checkbox::Checkbox;
        let lang = self.language;
        let current = desk.workspace.journal.autorun;
        let mut row=div().flex().flex_col().gap_1().mt_3()
            .child(Checkbox::new("daily-autorun").checked(self.daily_autorun)
                .label(lang.text("Открывать сегодняшнюю заметку при запуске","Open today's note on startup"))
                .on_click(cx.listener(move|s,checked:&bool,_,cx|{
                    s.daily_autorun=*checked;
                    s.saved_autorun=current;
                    s.error.clear();
                    cx.notify();
                })))
            .child(div().text_xs().text_color(muted).child(if desk.workspace.journal.daily{
                lang.text("Если заметки нет, приложение создаст её по шаблону при открытии хранилища.","Opening the vault creates the note from its template if it is missing.")
            }else{
                lang.text("Для автооткрытия включите модуль ежедневных заметок.","Enable Daily notes to use this option.")
            }));
        if self.saved_autorun != current {
            row = row.child(
                div()
                    .id("reload-daily-autorun")
                    .cursor_pointer()
                    .rounded_md()
                    .bg(desk.selected())
                    .px_2()
                    .py_1()
                    .child(lang.text(
                        "Автооткрытие изменилось. Взять текущее значение",
                        "Auto-open changed. Use current value",
                    ))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.saved_autorun = current;
                        s.daily_autorun = current;
                        s.error.clear();
                        cx.notify();
                    })),
            );
        }
        if self.saved_autorun != current || self.daily_autorun != current {
            let value = if current {
                lang.text("Вкл.", "On")
            } else {
                lang.text("Выкл.", "Off")
            };
            row = row.child(
                div()
                    .text_xs()
                    .child(format!("{} · {value}", lang.text("Сохранено", "Saved"))),
            );
        }
        row
    }

    pub(super) fn journal_import_row(&self, desk: &Desk, page: usize, cx: &Context<Self>) -> Div {
        let lang = self.language;
        let file = match page {
            7 => "daily-notes.json",
            8 => "templates.json",
            _ => "JSON",
        };
        let mut row = div().flex().flex_wrap().gap_2().mt_3();
        for paste in [true, false] {
            let label = if paste {
                format!(
                    "{} · {file}",
                    lang.text("Вставить из буфера", "Paste settings")
                )
            } else {
                lang.text("Вернуть сохранённые значения", "Reset to saved values")
                    .to_owned()
            };
            row = row.child(
                div()
                    .id(("journal-paste", page * 2 + usize::from(paste)))
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .rounded_md()
                    .bg(desk.selected())
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.error = s
                            .load_journal_fields(page, paste, w, cx)
                            .err()
                            .unwrap_or_default()
                            .into();
                        cx.notify();
                    })),
            );
        }
        row.child(div().text_xs().child(lang.text(
            "Переносятся только знакомые поля. Проверьте значения перед сохранением.",
            "Only recognized fields are copied. Review them before saving.",
        )))
    }
}
