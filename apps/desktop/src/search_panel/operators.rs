use super::*;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Operator {
    pub id: &'static str,
    ru: &'static str,
    en: &'static str,
}

impl Operator {
    pub(crate) const ALL: &[Operator] = &[
        Self::new("file", "file:  Имя файла", "file:  File name"),
        Self::new("path", "path:  Путь", "path:  File path"),
        Self::new("tag", "tag:  Тег", "tag:  Tag"),
        Self::new("property", "[ ]  Свойство", "[ ]  Property"),
        Self::new("content", "content:  Содержимое", "content:  Contents"),
        Self::new("line", "line:  Одна строка", "line:  Same line"),
        Self::new("block", "block:  Один блок", "block:  Same block"),
        Self::new("section", "section:  Один раздел", "section:  Same section"),
        Self::new("task", "task:  Задача", "task:  Task"),
        Self::new(
            "task-todo",
            "task-todo:  Активная задача",
            "task-todo:  Open task",
        ),
        Self::new(
            "task-done",
            "task-done:  Завершённая задача",
            "task-done:  Completed task",
        ),
        Self::new(
            "match-case",
            "match-case:  Учесть регистр",
            "match-case:  Match case",
        ),
        Self::new(
            "ignore-case",
            "ignore-case:  Без регистра",
            "ignore-case:  Ignore case",
        ),
    ];

    const fn new(id: &'static str, ru: &'static str, en: &'static str) -> Self {
        Self { id, ru, en }
    }

    pub(crate) fn label(self, lang: vault::UiLanguage) -> &'static str {
        lang.text(self.ru, self.en)
    }

    pub(crate) fn insert(
        self,
        input: &Entity<InputState>,
        w: &mut Window,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        let field = input.read(cx);
        if field.is_composing() || field.selections().len() != 1 {
            return Err("Finish composition and use one selection");
        }
        let text = field.value();
        let range = field.selected_range();
        let selected = text
            .get(range.clone())
            .ok_or("Invalid search selection")?
            .trim();
        let before = &text[..range.start];
        let after = &text[range.end..];
        let mut replacement = String::new();
        if before.ends_with(|c: char| !c.is_whitespace() && !matches!(c, '(' | '-' | ':')) {
            replacement.push(' ');
        }
        let property = self.id == "property";
        if property {
            replacement.push('[');
        } else {
            replacement.push_str(self.id);
            replacement.push(':');
            if !selected.is_empty() {
                replacement.push('(');
            }
        }
        let start = range.start + replacement.len();
        replacement.push_str(selected);
        let end = range.start + replacement.len();
        if property {
            replacement.push(']');
        } else if !selected.is_empty() {
            replacement.push(')');
        }
        if after.starts_with(|c: char| !c.is_whitespace() && !matches!(c, ')' | ']')) {
            replacement.push(' ');
        }
        if before.len() + replacement.len() + after.len() > 4096 {
            return Err("Search exceeds 4096 UTF-8 bytes");
        }
        let utf16 = before.encode_utf16().count()..text[..range.end].encode_utf16().count();
        input.update(cx, |field, cx| {
            field.replace_text_in_range(Some(utf16), &replacement, w, cx);
            field.set_selected_range(start..end, cx);
            field.focus(w, cx);
        });
        Ok(())
    }
}

pub(crate) fn select_text(
    input: &Entity<InputState>,
    range: Range<usize>,
    w: &mut Window,
    cx: &mut App,
) -> Result<(), &'static str> {
    let field = input.read(cx);
    if field.is_composing() || field.value().get(range.clone()).is_none() {
        return Err("Expected UTF-8 byte boundaries in the current query");
    }
    input.update(cx, |field, cx| {
        field.set_selected_range(range, cx);
        field.focus(w, cx);
    });
    Ok(())
}
