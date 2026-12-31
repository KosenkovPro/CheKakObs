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

impl Desk {
    pub(super) fn save_journal_form(
        &mut self,
        page: usize,
        journal: vault::Journal,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        journal_section(page).validate(&self.v, &self.workspace.journal, &journal)?;
        let mut next = self.workspace.clone();
        next.journal = journal;
        self.v.save_workspace(&self.workspace, &next)?;
        self.workspace = next;
        cx.notify();
        Ok(())
    }
}

// Same order as journal_fields, names from Section::snapshot.
const FIELD_NAMES: [&str; 11] = [
    "format",
    "folder",
    "template",
    "folder",
    "dateFormat",
    "timeFormat",
    "format",
    "folder",
    "template",
    "excluded",
    "template",
];

impl Preferences {
    pub(super) fn journal_conflicts(
        &self,
        page: usize,
        current: &vault::Journal,
    ) -> Vec<&'static str> {
        let values = journal_fields(current);
        let mut conflicts = journal_range(page)
            .filter(|&i| self.journal_base[i] != values[i])
            .map(|i| FIELD_NAMES[i])
            .collect::<Vec<_>>();
        if page == 7 && self.saved_autorun != current.autorun {
            conflicts.push("autorun");
        }
        if (7..=9).contains(&page)
            && self.saved_locales[page - 7] != date_languages(current)[page - 7]
        {
            conflicts.push("locale");
        }
        conflicts
    }

    pub(super) fn resolve_journal_field(
        &mut self,
        current: &vault::Journal,
        key: &str,
        use_saved: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let page = self.page;
        if !self.journal_conflicts(page, current).contains(&key) {
            return Err("Choose a field from journalForm.conflicts");
        }
        match key {
            "autorun" => {
                self.saved_autorun = current.autorun;
                if use_saved {
                    self.daily_autorun = current.autorun;
                }
            }
            "locale" => {
                let slot = page - 7;
                self.saved_locales[slot] = date_languages(current)[slot];
                if use_saved {
                    self.journal_locales[slot] = self.saved_locales[slot];
                }
            }
            _ => {
                let i = journal_range(page)
                    .find(|&i| FIELD_NAMES[i] == key)
                    .ok_or("Unknown journal field")?;
                let value = journal_fields(current)[i].to_owned();
                if use_saved {
                    self.fields[i].update(cx, |field, cx| field.set_value(value.clone(), w, cx));
                }
                self.journal_base[i] = value;
            }
        }
        self.suggestions = None;
        self.error.clear();
        Ok(())
    }

    pub(super) fn journal_dirty(&self, page: usize, current: &vault::Journal, cx: &App) -> bool {
        let values = journal_fields(current);
        journal_range(page).any(|i| self.fields[i].read(cx).value().as_str() != values[i])
            || (page == 7 && self.daily_autorun != current.autorun)
            || ((7..=9).contains(&page)
                && self.journal_locales[page - 7] != date_languages(current)[page - 7])
    }

    pub(super) fn load_journal_fields(
        &mut self,
        page: usize,
        current: &vault::Journal,
        source: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<usize, &'static str> {
        let lang = self.language;
        if journal_range(page).any(|i| self.fields[i].read(cx).is_composing()) {
            return Err(lang.text("Завершите ввод.", "Finish typing."));
        }
        let mut ignored = 0;
        let next = if let Some(source) = source {
            if self.journal_dirty(page, current, cx)
                || !self.journal_conflicts(page, current).is_empty()
            {
                return Err(lang.text(
                    "Сначала сохраните изменения или верните сохранённые значения.",
                    "Save or reset the current draft first.",
                ));
            }
            let draft = journal_section(page).draft(current, source).map_err(|_| {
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
            ignored = draft.ignored;
            draft.journal
        } else {
            current.clone()
        };
        let base = journal_fields(current);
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
        if (7..=9).contains(&page) {
            let slot = page - 7;
            self.saved_locales[slot] = date_languages(current)[slot];
            self.journal_locales[slot] = date_languages(&next)[slot];
        }
        self.suggestions = None;
        Ok(ignored)
    }
    pub(super) fn daily_startup_row(&self, desk: &Desk, muted: Rgba, cx: &Context<Self>) -> Div {
        use gpui_component::checkbox::Checkbox;
        let lang = self.language;
        let current = desk.workspace.journal.autorun;
        let mut row=div().flex().flex_col().gap_1().mt_3()
            .child(Checkbox::new("daily-autorun").checked(self.daily_autorun)
                .label(lang.text("Открывать сегодняшнюю заметку при запуске","Open today's note on startup"))
                .on_click(cx.listener(move|s,checked:&bool,_,cx|{
                    s.daily_autorun = *checked;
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
            10 => "JSON · excluded",
            12 => "JSON · template",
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
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .tab_index(0)
                    .focus_visible(|b| b.underline())
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .rounded_md()
                    .bg(desk.selected())
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let Some(owner) = s.desk.upgrade() else {
                            return;
                        };
                        let desk = owner.read(cx);
                        if !Arc::ptr_eq(&s.vault_session, &desk.vault_session)
                            || desk.v.name().is_none()
                        {
                            return;
                        }
                        let current = desk.workspace.journal.clone();
                        let source = paste.then(|| {
                            cx.read_from_clipboard()
                                .and_then(|item| item.text())
                                .unwrap_or_default()
                        });
                        s.error = s
                            .load_journal_fields(page, &current, source.as_deref(), w, cx)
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
