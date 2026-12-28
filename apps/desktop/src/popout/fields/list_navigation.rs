use super::*;

impl Sheet {
    fn selected_value(&self) -> Option<(&yaml::Field, &yaml::Value)> {
        let (row, col) = self.cursor?;
        let field = self.source.fields.as_ref().ok()?.get(row)?;
        Some((field, field.values.get(col.checked_sub(2)?)?))
    }

    fn selected_predicate(&self) -> Option<(&str, Option<&str>)> {
        let (row, col) = self.cursor?;
        let field = self.source.fields.as_ref().ok()?.get(row)?;
        match col {
            0 => None,
            1 => Some((&field.key, None)),
            n => Some((&field.key, Some(&field.values.get(n - 2)?.text))),
        }
    }

    fn selected_query(&self) -> Option<String> {
        let (key, value) = self.selected_predicate()?;
        yaml::search_query(key, value)
    }

    pub(super) fn navigation_hint(&self, d: &Desk) -> Div {
        let lang = d.appearance.language;
        let shortcut = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl"
        };
        let action = self.selected_value().and_then(|(f, v)| {
            if d.workspace.search_enabled && vault::tags::property_tag(&f.key, &v.text).is_some() {
                return Some(lang.text(
                    "Найти тег    + Shift  Изменить фильтр",
                    "Search tag    + Shift  Toggle filter",
                ));
            }
            if d.workspace.web && v.web_link().is_some() {
                return Some(lang.text("Открыть веб-страницу", "Open web page"));
            }
            let link = d.rendered_property_link(&self.source.path, v)?;
            Some(match link.kind {
                vault::FileKind::MissingNote if link.daily.is_some() => {
                    lang.text("Подготовить ежедневную заметку", "Prepare daily note")
                }
                vault::FileKind::Note if link.daily.is_some() => lang.text(
                    "Открыть день    + Shift  В новой вкладке",
                    "Open daily note    + Shift  New tab",
                ),
                vault::FileKind::MissingNote => lang.text("Подготовить заметку", "Prepare note"),
                vault::FileKind::Note => lang.text(
                    "Открыть    + Shift  В новой вкладке",
                    "Open    + Shift  New tab",
                ),
                vault::FileKind::Audio => lang.text("Воспроизвести", "Play audio"),
                _ => lang.text("Открыть файл", "Open file"),
            })
        });
        let can_search = d.workspace.search_enabled
            && self
                .selected_predicate()
                .is_some_and(|(key, value)| yaml::searchable(key, value));
        let hint = match action {
            Some(action) if can_search => format!(
                "{shortcut}+Enter  {action}   ·   + Alt  {}",
                lang.text("Поиск по свойству", "Property search")
            ),
            None if can_search => format!(
                "{shortcut}+Enter  {}",
                lang.text("Поиск по свойству", "Property search")
            ),
            Some(action) => format!("{shortcut}+Enter  {action}"),
            None => lang
                .text(
                    "↑ ↓  Свойство    ← →  Значение    Enter  Выбрать    Esc  Закрыть",
                    "↑ ↓  Property    ← →  Value    Enter  Select    Esc  Close",
                )
                .to_owned(),
        };
        let row = self
            .cursor
            .and_then(|(i, _)| self.source.fields.as_ref().ok()?.get(i));
        let can_move = row.is_some_and(|f| {
            !f.read_only
                && self
                    .source
                    .fields
                    .as_ref()
                    .is_ok_and(|fields| fields.len() > 1)
        });
        let item = self
            .selected_value()
            .is_some_and(|(f, _)| !f.read_only && f.list && f.values.len() > 1);
        let keys = if cfg!(target_os = "macos") {
            "⌥⇧"
        } else {
            "Alt+Shift+"
        };
        div()
            .text_xs()
            .text_color(d.muted_text())
            .child(div().child(hint))
            .when(can_move || item, |el| {
                let mut actions = Vec::new();
                if can_move {
                    actions.push(format!(
                        "{keys}↑↓  {}",
                        lang.text("Переместить свойство", "Move property")
                    ));
                }
                if item {
                    actions.push(format!(
                        "{keys}←→  {}",
                        lang.text("Переместить элемент", "Move item")
                    ));
                }
                el.child(div().child(actions.join("   ·   ")))
            })
    }

    pub(super) fn reorder_key(&self, e: &KeyDownEvent) -> Option<Pick> {
        let m = e.keystroke.modifiers;
        if e.is_held || !m.alt || !m.shift || m.control || m.platform {
            return None;
        }
        let (row, col) = self.cursor?;
        let fields = self.source.fields.as_ref().ok()?;
        let field = fields.get(row)?;
        let (item, to) = match e.keystroke.key.as_str() {
            "up" => (None, row.checked_sub(1)?),
            "down" => (None, row + 1),
            "left" => (Some(col.checked_sub(2)?), col.checked_sub(3)?),
            "right" => (Some(col.checked_sub(2)?), col.checked_sub(1)?),
            _ => return None,
        };
        let op = reorder::movement(fields, row, item, to)?;
        Some(Pick::Edit(field.key.clone(), op))
    }

    pub(super) fn selected_link(
        &self,
        vault: &Vault,
        workspace: &vault::Workspace,
        mut modifiers: Modifiers,
    ) -> Option<Pick> {
        if (modifiers.alt && !modifiers.shift) || self.selected_value().is_none() {
            return self.selected_query().map(Pick::SearchProperty);
        }
        let (field, v) = self.selected_value()?;
        if let Some(name) = vault::tags::property_tag(&field.key, &v.text) {
            return Some(Pick::SearchTag(name.to_owned(), modifiers.shift));
        }
        if workspace.web
            && let Some(url) = v.web_link()
        {
            return Some(Pick::Web(url));
        }
        let Some(link) = vault.journal_property_link(&workspace.journal, &self.source.path, v)
        else {
            return self.selected_query().map(Pick::SearchProperty);
        };
        // Ctrl/Cmd+Enter follows in place. Shift requests another tab.
        if !modifiers.shift {
            modifiers.control = false;
            modifiers.platform = false;
        }
        Some(Pick::Follow(link, modifiers))
    }
    // The type button precedes the property name. Values and the optional
    // append button follow it. The two footer actions occupy their own rows.
    pub(super) fn move_cursor(&mut self, key: &str) {
        let Ok(fields) = &self.source.fields else {
            self.cursor = Some((1, 1));
            self.scroll.scroll_to_item(1);
            return;
        };
        let last = fields.len() + 1;
        let (row, col) = self.cursor.unwrap_or((0, 1));
        let next = match key {
            "home" => 0,
            "end" => last,
            "up" if self.cursor.is_none() => last,
            "up" => row.saturating_sub(1),
            "down" if self.cursor.is_some() => (row + 1).min(last),
            _ => row,
        };
        let (first, end) = fields.get(next).map_or((1, 1), |f| {
            (
                usize::from(f.format().is_none()),
                1 + f.values.len() + usize::from(f.list || f.values.is_empty()),
            )
        });
        let column = match key {
            "left" => col.saturating_sub(1),
            "right" => col + 1,
            "home" | "end" => 1,
            _ => col,
        }
        .clamp(first, end);
        self.cursor = Some((next, column));
        self.scroll.scroll_to_item(next);
    }

    pub(super) fn selected_pick(&self, workspace: &vault::Workspace) -> Option<Pick> {
        let (row, col) = self.cursor?;
        let Ok(fields) = &self.source.fields else {
            return Some(Pick::Source);
        };
        if row == fields.len() {
            return Some(Pick::Edit(String::new(), Op::Add(Format::Text)));
        }
        if row == fields.len() + 1 {
            return Some(Pick::Source);
        }
        let field = fields.get(row)?;
        if field.read_only {
            return None;
        }
        let op = match col {
            0 => Op::Convert(field.conversion_target(workspace)?),
            1 => Op::Rename,
            n if n - 2 < field.values.len() => Op::Value(n - 2),
            _ if field.list || field.values.is_empty() => Op::Append,
            _ => return None,
        };
        Some(Pick::Edit(field.key.clone(), op))
    }
}
impl Popout {
    pub(super) fn navigate_fields(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.field_sheet.as_mut().filter(|s| s.edit.is_none()) else {
            return;
        };
        if key == "enter" {
            if let Ok(Some(pick)) = self
                .desk
                .read_with(cx, |d, _| sheet.selected_pick(&d.workspace))
            {
                let source = sheet.source.clone();
                self.pick_field(source, pick, w, cx);
            }
        } else {
            sheet.move_cursor(key);
            cx.notify();
        }
    }
}
