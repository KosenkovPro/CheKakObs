//! Resolve application notices when reading state, including after a locale
//! change. Never apply substring replacements to URLs or operating system errors.
use vault::UiLanguage;

const NOTICES: &[(&str, &str)] = &[
    (
        "Папка и шаблон выбраны по правилу сайта",
        "Folder and template selected by site rule",
    ),
    (
        "Правило сохранено для следующих вырезок",
        "Rule saved for future clips",
    ),
    (
        "Правило удалено. Текущая вырезка не изменена",
        "Rule removed. Current clip unchanged",
    ),
    ("Проверьте правила веб-вырезок", "Check the web clip rules"),
    (
        "Папка сайта недоступна",
        "The folder for this site is unavailable",
    ),
    (
        "Выберите существующую папку хранилища",
        "Choose an existing vault folder",
    ),
    (
        "Папка для веб-копий недоступна",
        "The web copy folder is unavailable",
    ),
    ("В буфере обмена нет текста", "No text on the clipboard"),
    ("Вырезка превышает 4 МиБ", "Clip exceeds 4 MiB"),
    (
        "Скопируйте вырезку в расширении CheKakObs",
        "Copy a clip from the CheKakObs extension",
    ),
    (
        "Проверьте заголовок и текст вырезки",
        "Check the title and text of the clip",
    ),
    (
        "Нет свободного имени для вложения",
        "No available filename for the attachment",
    ),
    ("Ошибка записи вложения", "Could not write the attachment"),
    (
        "Имя заметки занято. Повторите просмотр",
        "Note name taken. Review the clip again",
    ),
    (
        "Шаблон изменился. Повторите просмотр",
        "Template changed. Review the clip again",
    ),
    (
        "Используйте {{content}} и {{source}} не более одного раза",
        "Use {{content}} and {{source}} at most once each",
    ),
    (
        "Поместите {{content}} и {{source}} в отдельные абзацы вне свойств, списков и кода",
        "Place {{content}} and {{source}} in separate paragraphs outside properties, lists and code",
    ),
    (
        "Слишком большой или некорректный результат шаблона",
        "Template output is too large or invalid",
    ),
    ("Загрузка…", "Loading…"),
    ("Открытие…", "Opening…"),
    (
        "Не удалось открыть окно. Страница оставлена во вкладке.",
        "Could not open a window. Page kept in a tab.",
    ),
    ("Загрузка текста…", "Loading text…"),
    ("Подготовка текста…", "Preparing text…"),
    ("Веб-просмотр выключен", "Web viewer is disabled"),
    (
        "Домен заблокирован в настройках",
        "Domain blocked in settings",
    ),
    ("Переход заблокирован", "Navigation blocked"),
    (
        "Укажите адрес http:// или https:// без пароля",
        "Enter an HTTP or HTTPS address without credentials",
    ),
    ("Некорректный адрес", "Invalid address"),
    (
        "Некорректный адрес перенаправления",
        "Invalid redirect address",
    ),
    (
        "Переход с HTTPS на незащищённое соединение заблокирован",
        "Blocked a redirect from HTTPS to an insecure connection",
    ),
    ("Нет адреса перенаправления", "Redirect address missing"),
    ("Слишком много перенаправлений", "Too many redirects"),
    ("Не указан формат страницы", "Page content type missing"),
    ("Не удалось загрузить страницу", "Could not load the page"),
    ("Страница не загружена", "Page not loaded"),
    (
        "Не удалось прочитать страницу в пределах 4 МиБ",
        "Could not read the page within the 4 MiB limit",
    ),
    ("Документ превышает 4 МиБ", "Document exceeds 4 MiB"),
    (
        "Кодировка страницы не поддерживается или данные повреждены",
        "Unsupported page encoding or invalid text",
    ),
    (
        "Для чтения нужен HTML или обычный текст",
        "Reader requires HTML or plain text",
    ),
    ("Текст страницы превышает 2 МБ", "Page text exceeds 2 MB"),
    ("Нет текста для чтения", "No text to read"),
    ("Нет текста для поиска", "No text to search"),
    (
        "Страница слишком велика для поиска",
        "Page too large to search",
    ),
    (
        "Не удалось восстановить выделение",
        "Could not restore the selection",
    ),
    (
        "Текст слишком большой. Выделите нужный фрагмент и откройте чтение снова.",
        "Text too long. Select a passage and reopen Reader.",
    ),
    (
        "Открыт только выделенный фрагмент. Для чтения всей страницы снимите выделение в браузере.",
        "Showing only the selection. Clear the browser selection to read the entire page.",
    ),
    (
        "Страница сокращена. Список ссылок может быть неполным.",
        "Page shortened. Some links may be missing.",
    ),
    (
        "Не удалось скопировать Markdown. Выберите меньший непустой фрагмент.",
        "Could not copy Markdown. Select a smaller nonempty fragment.",
    ),
    (
        "WebKit недоступен. Поиск по исходному тексту.",
        "WebKit unavailable. Searching the original text.",
    ),
    (
        "Страница или выделение слишком велики. Сократите выделение или снимите его.",
        "Page or selection too large. Shorten or clear the selection.",
    ),
    (
        "Страница слишком велика для WebKit. Оставлен исходный текст.",
        "Page too large for WebKit. Showing the original text.",
    ),
    (
        "Не удалось прочитать страницу WebKit. Выделите текст в читалке перед сохранением.",
        "Could not read the WebKit page. Select text in the reader before saving.",
    ),
    (
        "Второй экран недоступен для WebKit",
        "Second display unavailable for WebKit",
    ),
    (
        "Не удалось открыть WebKit. Доступен режим чтения.",
        "Could not open WebKit. Reader is available.",
    ),
    (
        "WebKit · не удалось перенести представление",
        "WebKit · could not detach the view",
    ),
    (
        "WebKit · не удалось вернуть представление",
        "WebKit · could not dock the view",
    ),
    (
        "Пустая или слишком большая страница",
        "Page is empty or too large",
    ),
    (
        "Нет свободного имени для страницы",
        "No available filename for this page",
    ),
    ("Хранилище изменилось", "Vault changed"),
    (
        "Шаблон изменился или недоступен. Проверьте вырезку заново",
        "Template changed or unavailable. Review the clip again.",
    ),
];

pub(crate) fn display(message: &str, lang: UiLanguage) -> String {
    if message.is_empty() {
        return String::new();
    }
    for &(ru, en) in NOTICES {
        if message == ru || message == en {
            return lang.text(ru, en).to_owned();
        }
    }
    if let Some(reason) = message.strip_prefix("Правило пропущено · ") {
        let detail = NOTICES
            .iter()
            .find(|(ru, _)| *ru == reason)
            .map_or(reason, |(ru, en)| lang.text(ru, en));
        return format!(
            "{} · {detail}",
            lang.text("Правило пропущено", "Rule skipped")
        );
    }
    for (ru, en) in [
        ("Копия сохранена · ", "Copy saved · "),
        ("Не удалось вернуть вкладку · ", "Could not dock the tab · "),
    ] {
        if let Some(detail) = message
            .strip_prefix(ru)
            .or_else(|| message.strip_prefix(en))
        {
            return format!("{}{detail}", lang.text(ru, en));
        }
    }
    message.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_follow_language_without_rewriting_paths_or_diagnostics() {
        for &(ru, en) in NOTICES {
            assert_eq!(display(ru, UiLanguage::En), en);
            assert_eq!(display(en, UiLanguage::Ru), ru);
        }
        let saved = "Копия сохранена · Папка/Загрузка… · №1.md";
        assert_eq!(
            display(saved, UiLanguage::En),
            "Copy saved · Папка/Загрузка… · №1.md"
        );
        let detail = "HTTP 500 · Не удалось загрузить страницу";
        assert_eq!(display(detail, UiLanguage::En), detail);
    }
}
