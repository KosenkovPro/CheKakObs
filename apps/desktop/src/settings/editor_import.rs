use super::*;
use gpui_component::checkbox::Checkbox;
use vault::editor_import::{Change, Module, Preview};

#[derive(Clone)]
pub(crate) struct Plan {
    pub(super) session: Arc<()>,
    pub(crate) preview: Preview,
    digest: String,
}

impl Plan {
    pub(crate) fn build(d: &Desk, source: &str, modules: bool) -> Result<Self, &'static str> {
        Ok(Self {
            session: d.vault_session.clone(),
            preview: if modules {
                Preview::parse_modules(&d.workspace, source)?
            } else {
                Preview::parse(&d.v, &d.workspace, source)?
            },
            digest: format!("{modules}:{}", crate::mcp_session::digest_hex(source)),
        })
    }
    pub(crate) fn token(&self) -> String {
        crate::mcp_session::digest_hex(&format!(
            "{:p}:{}:{:?}",
            Arc::as_ptr(&self.session),
            self.digest,
            self.preview
        ))
    }
}

pub(super) fn view_label(view: vault::DefaultView, lang: vault::UiLanguage) -> &'static str {
    match view {
        vault::DefaultView::Read => lang.text("Чтение", "Read"),
        vault::DefaultView::Edit => lang.text("Правка", "Edit"),
        vault::DefaultView::Inherit => lang.text("Как в текущей вкладке", "Inherit current view"),
    }
}

fn label(change: &Change, lang: vault::UiLanguage) -> &'static str {
    match change {
        Change::Module(module, _) => match module {
            Module::Files => lang.text("Файловый менеджер", "File explorer"),
            Module::Search => lang.text("Поиск", "Search"),
            Module::Quick => lang.text("Быстрый переход", "Quick switcher"),
            Module::Graph => lang.text("Граф", "Graph view"),
            Module::Backlinks => lang.text("Обратные ссылки", "Backlinks"),
            Module::Canvas => "Canvas",
            Module::Outgoing => lang.text("Исходящие ссылки", "Outgoing links"),
            Module::Tags => lang.text("Теги", "Tags"),
            Module::Properties => lang.text("Свойства", "Properties view"),
            Module::Preview => lang.text("Предпросмотр", "Page preview"),
            Module::Daily => lang.text("Ежедневные заметки", "Daily notes"),
            Module::Templates => lang.text("Шаблоны", "Templates"),
            Module::Composer => lang.text("Компоновщик заметок", "Note composer"),
            Module::Palette => lang.text("Палитра команд", "Command palette"),
            Module::Slash => lang.text("Команды через косую черту", "Slash commands"),
            Module::Bookmarks => lang.text("Закладки", "Bookmarks"),
            Module::Unique => lang.text("Уникальная заметка", "Unique note creator"),
            Module::Random => lang.text("Случайная заметка", "Random note"),
            Module::Outline => lang.text("Структура", "Outline"),
            Module::Words => lang.text("Статистика текста", "Word count"),
            Module::Slides => lang.text("Презентации", "Slides"),
            Module::Recorder => lang.text("Диктофон", "Audio recorder"),
            Module::Workspaces => lang.text("Рабочие пространства", "Workspaces"),
            Module::Recovery => lang.text("Восстановление файлов", "File recovery"),
            Module::Web => lang.text("Веб-просмотр", "Web viewer"),
            Module::Footnotes => lang.text("Сноски", "Footnotes"),
            Module::Bases => "Bases",
        },
        Change::Notes(_) => lang.text("Папка новых заметок", "New note folder"),
        Change::Attachments(_) => lang.text("Папка новых вложений", "New attachment folder"),
        Change::DefaultView(_) => lang.text("Режим новых вкладок", "Default view for new tabs"),
        Change::Header(_) => lang.text("Заголовок вкладки", "Tab title bar"),
        Change::Live(_) => lang.text("Режим правки", "Editing mode"),
        Change::Numbers(_) => lang.text("Номера строк", "Line numbers"),
        Change::Guides(_) => lang.text("Направляющие отступов", "Indentation guides"),
        Change::HardTabs(_) => lang.text("Табуляция вместо пробелов", "Use tabs instead of spaces"),
        Change::Indent(_) => lang.text("Ширина табуляции", "Tab size"),
        Change::SpellingLanguages(_) => lang.text("Языки проверки орфографии", "Spellcheck languages"),
        Change::Spellcheck(_) => lang.text("Проверка орфографии", "Spellcheck"),
        Change::FoldHeading(_) => lang.text("Сворачивание заголовков", "Fold heading"),
        Change::FoldIndent(_) => lang.text("Сворачивание отступов", "Fold indent"),
        Change::SmartLists(_) => lang.text("Умные списки", "Smart lists"),
        Change::ConvertHtml(_) => lang.text("Преобразование HTML в Markdown", "Convert pasted HTML to Markdown"),
        Change::PairMarkdown(_) => lang.text("Парные символы Markdown", "Auto-pair Markdown syntax"),
        Change::CloseBrackets(_) => lang.text("Автозакрытие скобок", "Auto-pair brackets"),
        Change::Readable(_) => lang.text("Читаемая ширина строки", "Readable line length"),
        Change::Title(_) => lang.text("Заголовок в заметке", "Inline title"),
        Change::Strict(_) => lang.text("Строгие переносы строк", "Strict line breaks"),
        Change::Properties(_) => lang.text("Свойства в документе", "Properties in document"),
        Change::Markdown(_) => lang.text("Ссылки Markdown", "Markdown links"),
        Change::LinkPath(_) => lang.text("Путь новых ссылок", "New link format"),
    }
}
fn value(change: &Change, lang: vault::UiLanguage) -> String {
    match change {
        Change::Notes(path) | Change::Attachments(path) => match path.as_str() {
            "/" => lang.text("Корень хранилища", "Vault root"),
            "./" => lang.text("Папка заметки", "Note folder"),
            _ => return format!("«{path}»"),
        },
        Change::DefaultView(v) => view_label(*v,lang),
        Change::Live(true) => "Live Preview",
        Change::Live(false) => lang.text("Исходник", "Source"),
        Change::Properties(vault::PropertyDisplay::Visible) => lang.text("Показывать", "Visible"),
        Change::Properties(vault::PropertyDisplay::Hidden) => lang.text("Скрывать", "Hidden"),
        Change::Properties(vault::PropertyDisplay::Source) => "YAML",
        Change::LinkPath(vault::LinkPath::Shortest) => lang.text("Кратчайший", "Shortest"),
        Change::LinkPath(vault::LinkPath::Vault) => lang.text("От корня", "From vault root"),
        Change::LinkPath(vault::LinkPath::Relative) => lang.text("От заметки", "Relative to note"),
        Change::SpellingLanguages(v) => super::dictionary::label(*v,lang),
        Change::Indent(n) => return n.to_string(),
        _ if change.value() == "true" => lang.text("Вкл.", "On"),
        _ => lang.text("Выкл.", "Off"),
    }
    .into()
}

impl Preferences {
    pub(super) fn editor_import_panel(&self, bg: Rgba, muted: Rgba, cx: &Context<Self>) -> Div {
        let lang = self.language;
        let modules = self.page == 6;
        let file = if modules {
            "core-plugins.json"
        } else {
            "app.json"
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .py_2()
            .border_b_1()
            .border_color(bg);
        let Some(plan) = &self.editor_import else {
            let title = if modules {
                lang.text(
                    "Импортировать core-plugins.json из буфера обмена…",
                    "Import core-plugins.json from clipboard…",
                )
            } else {
                lang.text(
                    "Импортировать app.json из буфера обмена…",
                    "Import app.json from clipboard…",
                )
            };
            let hint = if modules {
                lang.text(
                    "Отключение модуля может закрыть его вкладки. Код расширений не запускается.",
                    "Disabling a module may close its tabs. No plugin code is run.",
                )
            } else {
                lang.text(
                    "Проверьте параметры новых вкладок, редактора, ссылок и папок перед переносом из Obsidian.",
                    "Review new tab, editor, link and folder settings before importing from Obsidian.",
                )
            };
            return panel
                .child(
                    div()
                        .id("paste-editor-settings")
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label(title)
                        .cursor_pointer()
                        .rounded_md()
                        .bg(bg)
                        .px_2()
                        .py_1()
                        .child(title)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.page != (if modules { 6 } else { 3 }) || s.editor_import.is_some()
                            {
                                return;
                            }
                            let Some(owner) = s.desk.upgrade() else {
                                return;
                            };
                            let d = owner.read(cx);
                            if !Arc::ptr_eq(&s.vault_session, &d.vault_session) {
                                return;
                            }
                            let input = cx
                                .read_from_clipboard()
                                .and_then(|item| item.text())
                                .unwrap_or_default();
                            match Plan::build(d, &input, modules) {
                                Ok(plan) => {
                                    s.editor_import = Some(plan);
                                    s.error.clear();
                                }
                                Err(_) => {
                                    s.error = format!("{file} · {}", s.language.text(
                            "Скопируйте объект JSON до 64 КиБ и 512 полей без повторов.",
                            "Copy a JSON object up to 64 KiB and 512 unique fields."))
                                }
                            }
                            cx.notify();
                        })),
                )
                .child(div().text_xs().text_color(muted).child(hint));
        };
        let count = plan.preview.count();
        let token = plan.token();
        panel = panel
            .child(div().child(lang.text("Перенос настроек Obsidian", "Import Obsidian settings")))
            .child(div().text_xs().text_color(muted).child(format!(
                "{} {} · {} {}",
                lang.text("Выбрано", "Selected"),
                count,
                lang.text("Пропущено полей", "Ignored fields"),
                plan.preview.ignored
            )));
        if modules
            && plan.preview.items.iter().any(|i| {
                matches!(i.before, Change::Module(Module::Recovery, true))
                    && matches!(i.after, Some(Change::Module(Module::Recovery, false)))
            })
        {
            panel = panel.child(div().text_sm().child(lang.text(
                "Отключение восстановления остановит сохранение новых версий. Этот пункт нужно выбрать отдельно.",
                "Disabling file recovery stops new version snapshots. Select this change separately."
            )));
        }
        for (i, item) in plan.preview.items.iter().enumerate() {
            let name = label(&item.before, lang);
            let Some(after) = &item.after else {
                panel = panel.child(div().text_color(muted).child(format!(
                    "{name} · {}",
                    match item.before {
                        Change::Notes(_) | Change::Attachments(_) => lang.text(
                            "Папка недоступна или задана неверно",
                            "Folder unavailable or invalid"
                        ),
                        _ => lang.text("Неподдерживаемое значение", "Unsupported value"),
                    }
                )));
                continue;
            };
            let old = value(&item.before, lang);
            if after == &item.before {
                panel = panel.child(div().text_color(muted).child(format!("{name} · {old}")));
                continue;
            }
            let expected = token.clone();
            panel = panel.child(
                Checkbox::new(("editor-import-field", i))
                    .checked(item.selected)
                    .label(format!("{name} · {old} → {}", value(after, lang)))
                    .on_click(cx.listener(move |s, checked: &bool, _, cx| {
                        if let Some(plan) = s.editor_import.as_mut()
                            && plan.token() == expected
                        {
                            plan.preview.items[i].selected = *checked;
                            cx.notify();
                        }
                    })),
            );
        }
        let mut controls = div().flex().gap_2().flex_wrap().child(
            div()
                .id("cancel-editor-settings")
                .tab_index(0)
                .role(Role::Button)
                .aria_label(lang.text("Отменить импорт", "Cancel import"))
                .px_2()
                .py_1()
                .cursor_pointer()
                .rounded_md()
                .bg(bg)
                .child(lang.text("Отмена", "Cancel"))
                .on_click(cx.listener(|s, _, _, cx| {
                    s.editor_import = None;
                    s.error.clear();
                    cx.notify();
                })),
        );
        if count > 0 {
            controls = controls.child(
                div()
                    .id("apply-editor-settings")
                    .tab_index(0)
                    .role(Role::Button)
                    .aria_label(
                        lang.text("Применить выбранные изменения", "Apply selected changes"),
                    )
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .rounded_md()
                    .bg(bg)
                    .child(format!("{} · {count}", lang.text("Применить", "Apply")))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let Some(plan) = &s.editor_import else { return };
                        if plan.token() != token {
                            return;
                        }
                        s.apply(Setting::ImportEditor(Box::new(plan.clone())), cx);
                        if s.error.is_empty() {
                            s.editor_import = None
                        }
                        s.body_scroll.set_offset(Point::default());
                        cx.notify();
                    })),
            );
        }
        panel.child(controls)
    }
}
