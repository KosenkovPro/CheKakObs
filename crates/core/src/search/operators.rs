/// Shared menu order, identifiers and labels for vault and graph search.
#[derive(Clone, Copy, PartialEq)]
pub struct SearchOperator {
    pub id: &'static str,
    ru: &'static str,
    en: &'static str,
    pub calendar: bool,
}

impl SearchOperator {
    pub const ALL: &[SearchOperator] = &[
        Self::new("file", "file:  Имя файла", "file:  File name"),
        Self::new("path", "path:  Путь", "path:  File path"),
        Self::new("tag", "tag:  Тег", "tag:  Tag"),
        Self::new("exactTag", "Тег без вложенных тегов", "Tag without subtags"),
        Self::new("property", "[ ]  Свойство", "[ ]  Property"),
        Self::new("wiki", "[[…]]  Ссылка", "[[…]]  Wiki link"),
        Self::new("embed", "![[…]]  Вложение", "![[…]]  Embed"),
        Self::date(
            "yesterday",
            "Дата свойства · Вчера",
            "Property date · Yesterday",
        ),
        Self::date("today", "Дата свойства · Сегодня", "Property date · Today"),
        Self::date(
            "tomorrow",
            "Дата свойства · Завтра",
            "Property date · Tomorrow",
        ),
        Self::date(
            "lastWeek",
            "Дата свойства · Прошлая неделя",
            "Property date · Last week",
        ),
        Self::date(
            "thisWeek",
            "Дата свойства · Эта неделя",
            "Property date · This week",
        ),
        Self::date(
            "nextWeek",
            "Дата свойства · Следующая неделя",
            "Property date · Next week",
        ),
        Self::date(
            "lastMonth",
            "Дата свойства · Прошлый месяц",
            "Property date · Last month",
        ),
        Self::date(
            "thisMonth",
            "Дата свойства · Этот месяц",
            "Property date · This month",
        ),
        Self::date(
            "nextMonth",
            "Дата свойства · Следующий месяц",
            "Property date · Next month",
        ),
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
        Self::new("group", "(…)  Сгруппировать", "(…)  Group terms"),
        Self::new("exclude", "−(…)  Исключить", "−(…)  Exclude terms"),
        Self::new("phrase", "«…»  Точная фраза", "“…”  Exact phrase"),
        Self::new(
            "regex",
            "/…/  Регулярное выражение",
            "/…/  Regular expression",
        ),
        Self::new("precededBy", "После префикса", "Preceded by"),
        Self::new("notPrecededBy", "Без префикса", "Not preceded by"),
        Self::new("followedBy", "Перед суффиксом", "Followed by"),
        Self::new("notFollowedBy", "Без суффикса", "Not followed by"),
    ];

    const fn new(id: &'static str, ru: &'static str, en: &'static str) -> Self {
        Self {
            id,
            ru,
            en,
            calendar: false,
        }
    }

    const fn date(id: &'static str, ru: &'static str, en: &'static str) -> Self {
        Self {
            id,
            ru,
            en,
            calendar: true,
        }
    }

    pub fn label(self, lang: crate::UiLanguage) -> &'static str {
        lang.text(self.ru, self.en)
    }
}
