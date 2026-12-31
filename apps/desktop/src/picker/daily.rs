use super::*;
use crate::properties::DatePick;

pub(super) struct MonthNotes {
    vault: std::sync::Weak<Vault>,
    first: String,
    journal: vault::Journal,
    days: vault::DailyMonth,
}

impl Picker {
    pub(crate) fn indexed_days(&self, desk: &Desk, month: &str) -> vault::DailyMonth {
        let journal = &desk.workspace.journal;
        let mut cache = self.month_notes.borrow_mut();
        if let Some(saved) = cache.as_ref()
            && saved.vault.ptr_eq(&Arc::downgrade(&desk.v))
            && saved.first == month
            && saved.journal == *journal
        {
            return saved.days.clone();
        }
        let days = desk.v.daily_month(journal, month);
        *cache = Some(MonthNotes {
            vault: Arc::downgrade(&desk.v),
            first: month.to_owned(),
            journal: journal.clone(),
            days: days.clone(),
        });
        days
    }

    pub(super) fn daily_key(&self, key: &str) -> Option<DatePick> {
        let Mode::Daily(first, _) = &self.mode else {
            return None;
        };
        let forward = matches!(key, "pagedown" | "down");
        let delta = if forward { 1 } else { -1 };
        if matches!(key, "pageup" | "pagedown") {
            let next = vault::properties::month(first, delta)?;
            return Some(DatePick::Month(next.first.to_string()));
        }
        if self.query.len() == 7 && first.starts_with(&self.query) {
            let day = if forward {
                1
            } else {
                vault::properties::month(first, 0)?.days
            };
            return Some(DatePick::Day(format!("{}-{day:02}", self.query)));
        }
        vault::properties::shift_calendar_day(&self.query, delta).map(DatePick::Day)
    }
}

impl Desk {
    pub(crate) fn start_daily_calendar(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.start_daily_in(None, w, cx);
    }

    pub(crate) fn start_daily_in(
        &mut self,
        origin: Option<popout::DailyOrigin>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.journal.daily {
            return;
        }
        match vault::Journal::default().clock_text(false) {
            Ok(day) => self.start_picker(Mode::Daily(day, origin), w, cx),
            Err(error) => self.status = error,
        }
    }

    pub(super) fn pick_daily_date(
        &mut self,
        pick: DatePick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &mut self.picker else { return };
        if !matches!(p.mode, Mode::Daily(..)) || p.input.read(cx).is_composing() {
            return;
        }
        let value = match pick {
            DatePick::Day(day) => day,
            DatePick::Month(first) => first.strip_suffix("-01").unwrap_or(&first).to_owned(),
            DatePick::Step(_) => return,
        };
        p.cancel_enter();
        p.input.clone().update(cx, |field, cx| {
            field.set_value(value.clone(), w, cx);
            field.focus(w, cx);
        });
        self.filter_picker(value, 0, cx);
    }

    pub(crate) fn jump_daily_note(
        &mut self,
        next: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = &self.picker else { return false };
        if !matches!(p.mode, Mode::Daily(..))
            || p.pending
            || p.rows.is_empty()
            || p.input.read(cx).is_composing()
            || p.tab_input_pending(cx)
        {
            return false;
        }
        if !self.daily_current(p) {
            self.daily_jump_error(cx);
            return false;
        }
        let Some(p) = &mut self.picker else {
            return false;
        };
        p.cancel_enter();
        p.pending = true;
        p.error.clear();
        p.cancel.store(true, Ordering::Relaxed);
        p.cancel = Arc::default();
        let token = p.cancel.clone();
        let anchor = crate::journal::DailyAnchor::Date(p.query.clone(), token.clone());
        self.lookup_daily(anchor, next, w, cx, move |d, result, w, cx| {
            let Some(p) = d
                .picker
                .as_mut()
                .filter(|p| matches!(p.mode, Mode::Daily(..)) && Arc::ptr_eq(&p.cancel, &token))
            else {
                return;
            };
            p.pending = false;
            if p.input.read(cx).is_composing() || p.tab_input_pending(cx) {
                return;
            }
            if !d.picker.as_ref().is_some_and(|p| d.daily_current(p)) {
                d.daily_jump_error(cx);
                return;
            }
            match result {
                Some(Ok(date)) => d.pick_daily_date(DatePick::Day(date), w, cx),
                Some(Err(_)) => {
                    let lang = d.appearance.language;
                    if let Some(p) = &mut d.picker {
                        p.error = if next {
                            lang.text("Более поздних записей нет", "No later notes")
                        } else {
                            lang.text("Более ранних записей нет", "No earlier notes")
                        }
                        .into();
                    }
                }
                None => d.daily_jump_error(cx),
            }
        });
        cx.notify();
        true
    }

    fn daily_jump_error(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.picker {
            p.cancel_enter();
            p.error = self
                .appearance
                .language
                .text(
                    "Выбор изменился. Откройте календарь заново",
                    "Selection changed. Reopen calendar",
                )
                .into();
            cx.notify();
        }
    }

    pub(super) fn daily_jumps(&self, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let mut row = div()
            .flex()
            .justify_between()
            .text_xs()
            .text_color(self.accent());
        for (next, id, label) in [
            (
                false,
                "daily-earlier",
                lang.text("Предыдущая запись · Ctrl+↑", "Previous note · Ctrl+↑"),
            ),
            (
                true,
                "daily-later",
                lang.text("Следующая запись · Ctrl+↓", "Next note · Ctrl+↓"),
            ),
        ] {
            row = row.child(
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label)
                    .tab_index(0)
                    .focus_visible(|el| el.underline())
                    .cursor_pointer()
                    .py_1()
                    .hover(|el| el.underline())
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.jump_daily_note(next, w, cx);
                    })),
            );
        }
        row
    }

    pub(super) fn daily_choice(&self, date: &str) -> Option<(String, Cmd)> {
        let link = self.v.daily_property_link(&self.workspace.journal, date)?;
        let lang = self.appearance.language;
        let action = if self.v.contains_note(&link.path) {
            lang.text("Открыть", "Open")
        } else {
            lang.text("Проверить создание", "Review creation")
        };
        Some((format!("{action}   {}", link.path), Cmd::Open(link.path)))
    }

    pub(crate) fn daily_current(&self, p: &Picker) -> bool {
        if matches!(&p.mode,Mode::Daily(_,Some(source)) if !source.current(self)) {
            return false;
        }
        match (self.daily_choice(&p.query), p.rows.first()) {
            (Some((label, Cmd::Open(path))), Some((shown, Cmd::Open(expected)))) => {
                label == *shown && path == *expected
            }
            (None, None) => true,
            _ => false,
        }
    }

    pub(super) fn choose_daily_date(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.picker else { return };
        let Some((_, Cmd::Open(path))) = p.rows.first() else {
            return;
        };
        let Mode::Daily(_, origin) = &p.mode else {
            return;
        };
        let origin = origin.clone();
        let date = p.query.clone();
        if origin.as_ref().is_some_and(|o| !o.current(self)) {
            self.dismiss_picker(w, cx);
            self.status = self
                .appearance
                .language
                .text(
                    "Исходная вкладка изменилась. Откройте календарь заново",
                    "Original tab changed. Reopen the calendar",
                )
                .into();
            return;
        }
        if !self.daily_current(p) {
            self.filter_picker(date, 0, cx);
            if let Some(p) = &mut self.picker {
                p.error = self
                    .appearance
                    .language
                    .text(
                        "Путь или состояние заметки изменились. Проверьте выбор",
                        "Path or note state changed. Check selection",
                    )
                    .into();
            }
            return;
        }
        let path = path.clone();
        self.dismiss_picker(w, cx);
        if self.v.contains_note(&path) {
            if let Some(source) = origin {
                if let Err(message) = source.open(self, path, w, cx) {
                    self.status = message;
                }
            } else {
                self.action(Cmd::Open(path), w, cx);
            }
        } else if let Err(error) = self.prepare_property_daily(&date, &path, origin.clone(), w, cx)
        {
            self.start_picker(Mode::Daily(date, origin), w, cx);
            if let Some(p) = &mut self.picker {
                p.error = error
            } else {
                self.status = error
            }
            cx.notify();
        }
    }
}
