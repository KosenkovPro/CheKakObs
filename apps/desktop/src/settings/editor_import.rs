use super::*;
use gpui_component::checkbox::Checkbox;
use vault::editor_import::{Change, Module, Preview};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileViews {
    explorer: bool,
    quick: bool,
}

impl FileViews {
    fn capture(w: &vault::Workspace) -> Self {
        Self {
            explorer: w.files_enabled,
            quick: w.quick_switcher && w.quick_attachments,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Plan {
    pub(super) session: Arc<()>,
    pub(crate) preview: Preview,
    digest: String,
    modules: bool,
    network_pages: Option<(String, usize, usize)>,
    files: Vec<file_modules::Impact>,
    views: FileViews,
}

impl Plan {
    pub(crate) fn build(d: &Desk, source: &str, modules: bool) -> Result<Self, &'static str> {
        Ok(Self {
            session: d.vault_session.clone(),
            views: FileViews::capture(&d.workspace),
            preview: if modules {
                Preview::parse_modules(&d.workspace, source)?
            } else {
                Preview::parse(&d.v, &d.workspace, source)?
            },
            modules,
            files: [file_modules::Kind::Canvas, file_modules::Kind::Bases]
                .into_iter()
                .filter(|kind| modules && kind.module().current(&d.workspace))
                .map(|kind| kind.capture(d))
                .collect(),
            network_pages: (modules && d.workspace.web).then(|| {
                let (pages, windows) = d.network_page_count();
                (d.network_page_stamp(), pages, windows)
            }),
            digest: format!("{modules}:{}", crate::mcp_session::digest_hex(source)),
        })
    }
    fn closing_files(&self) -> impl Iterator<Item = &file_modules::Impact> {
        self.files.iter().filter(|impact| self.preview.items.iter().any(|i| {
            i.selected && matches!(&i.after, Some(Change::Module(m, false)) if *m == impact.kind.module())
        }))
    }

    pub(super) fn files_unchanged(&self, d: &Desk) -> bool {
        self.closing_files()
            .all(|impact| *impact == impact.kind.capture(d))
    }

    pub(crate) fn file_impact(&self) -> Vec<serde_json::Value> {
        self.closing_files().map(|impact| impact.record()).collect()
    }

    fn visibility_change(&self) -> Option<(bool, bool)> {
        self.preview
            .items
            .iter()
            .find_map(|i| match (&i.before, &i.after) {
                (Change::OtherFiles(old), Some(Change::OtherFiles(new))) if old != new => {
                    Some((*new, i.selected))
                }
                _ => None,
            })
    }

    pub(crate) fn file_visibility(&self) -> Option<serde_json::Value> {
        let (show, selected) = self.visibility_change()?;
        Some(serde_json::json!({
            "selected":selected, "showOtherFiles":show,
            "explorerIfApplied":show && self.views.explorer,
            "quickSwitcherIfApplied":show && self.views.quick,
            "revealOnly":true
        }))
    }

    pub(super) fn visibility_current(&self, d: &Desk) -> bool {
        !matches!(self.visibility_change(), Some((_, true)))
            || self.views == FileViews::capture(&d.workspace)
    }

    fn disables_web(&self) -> bool {
        self.preview.items.iter().any(|i| {
            i.selected
                && matches!(i.before, Change::Module(Module::Web, true))
                && matches!(i.after, Some(Change::Module(Module::Web, false)))
        })
    }

    pub(crate) fn web_impact(&self) -> Option<serde_json::Value> {
        let (_, pages, windows) = self
            .network_pages
            .as_ref()
            .filter(|_| self.disables_web())?;
        Some(serde_json::json!({"pages":pages,"detached":windows,"preservesLocalVideo":true}))
    }

    pub(super) fn web_unchanged(&self, d: &Desk) -> bool {
        !self.disables_web()
            || self
                .network_pages
                .as_ref()
                .is_some_and(|(stamp, _, _)| *stamp == d.network_page_stamp())
    }

    pub(crate) fn selected_exclusions(&self) -> Option<(&str, &str)> {
        self.preview
            .items
            .iter()
            .find_map(|item| match (&item.before, item.after.as_ref()) {
                (Change::Exclusions(old), Some(Change::Exclusions(new))) if item.selected => {
                    Some((old.as_str(), new.as_str()))
                }
                _ => None,
            })
    }

    pub(super) fn review_kind(&self) -> &'static str {
        if self.modules {
            "corePlugins"
        } else {
            "editor"
        }
    }
    pub(crate) fn token(&self) -> String {
        crate::mcp_session::digest_hex(&format!(
            "{:p}:{}:{:?}:{:?}:{:?}:{:?}",
            Arc::as_ptr(&self.session),
            self.digest,
            self.preview,
            self.network_pages.as_ref().filter(|_| self.disables_web()),
            self.closing_files().collect::<Vec<_>>(),
            self.visibility_change().map(|_| self.views)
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
        Change::Exclusions(_) => {
            lang.text("Исключённые файлы и папки", "Excluded files and folders")
        }
        Change::Module(module, _) => crate::command_modules::module_title(*module, lang),
        Change::Notes(_) => lang.text("Папка новых заметок", "New note folder"),
        Change::Attachments(_) => lang.text("Папка новых вложений", "New attachment folder"),
        Change::DefaultView(_) => lang.text("Режим новых вкладок", "Default view for new tabs"),
        Change::Header(_) => lang.text("Заголовок вкладки", "Tab title bar"),
        Change::Live(_) => lang.text("Режим правки", "Editing mode"),
        Change::Numbers(_) => lang.text("Номера строк", "Line numbers"),
        Change::Guides(_) => lang.text("Направляющие отступов", "Indentation guides"),
        Change::HardTabs(_) => lang.text("Табуляция вместо пробелов", "Use tabs instead of spaces"),
        Change::Indent(_) => lang.text("Ширина табуляции", "Tab size"),
        Change::SpellingLanguages(_) => {
            lang.text("Языки проверки орфографии", "Spellcheck languages")
        }
        Change::Spellcheck(_) => lang.text("Проверка орфографии", "Spellcheck"),
        Change::FoldHeading(_) => lang.text("Сворачивание заголовков", "Fold heading"),
        Change::FoldIndent(_) => lang.text("Сворачивание отступов", "Fold indent"),
        Change::Vim(_) => lang.text("Клавиши Vim", "Vim key bindings"),
        Change::SmartLists(_) => lang.text("Умные списки", "Smart lists"),
        Change::ConvertHtml(_) => lang.text(
            "Преобразование HTML в Markdown",
            "Convert pasted HTML to Markdown",
        ),
        Change::PairMarkdown(_) => {
            lang.text("Парные символы Markdown", "Auto-pair Markdown syntax")
        }
        Change::CloseBrackets(_) => lang.text("Автозакрытие скобок", "Auto-pair brackets"),
        Change::Readable(_) => lang.text("Читаемая ширина строки", "Readable line length"),
        Change::Title(_) => lang.text("Заголовок в заметке", "Inline title"),
        Change::Strict(_) => lang.text("Строгие переносы строк", "Strict line breaks"),
        Change::Properties(_) => lang.text("Свойства в документе", "Properties in document"),
        Change::Markdown(_) => lang.text("Ссылки Markdown", "Markdown links"),
        Change::OtherFiles(_) => lang.text("Показывать все расширения", "Show all file extensions"),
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
        Change::Exclusions(s) if s.is_empty() => lang.text("Нет исключений", "No exclusions"),
        Change::Exclusions(s) => return s.clone(),
        Change::DefaultView(v) => view_label(*v, lang),
        Change::Live(true) => "Live Preview",
        Change::Live(false) => lang.text("Исходник", "Source"),
        Change::Properties(vault::PropertyDisplay::Visible) => lang.text("Показывать", "Visible"),
        Change::Properties(vault::PropertyDisplay::Hidden) => lang.text("Скрывать", "Hidden"),
        Change::Properties(vault::PropertyDisplay::Source) => "YAML",
        Change::LinkPath(vault::LinkPath::Shortest) => lang.text("Кратчайший", "Shortest"),
        Change::LinkPath(vault::LinkPath::Vault) => lang.text("От корня", "From vault root"),
        Change::LinkPath(vault::LinkPath::Relative) => lang.text("От заметки", "Relative to note"),
        Change::SpellingLanguages(v) => super::dictionary::label(*v, lang),
        Change::Indent(n) => return n.to_string(),
        _ if change.value() == "true" => lang.text("Вкл.", "On"),
        _ => lang.text("Выкл.", "Off"),
    }
    .into()
}

pub(super) fn web_notice(lang: vault::UiLanguage, pages: usize, windows: usize) -> String {
    format!(
        "{} {pages}, {} {windows}. {}",
        lang.text(
            "При отключении закроются веб-страницы ·",
            "Disabling closes web pages ·"
        ),
        lang.text("из них в отдельных окнах ·", "including detached pages ·"),
        lang.text(
            "Локальные видео останутся открыты.",
            "Local videos will stay open."
        )
    )
}

impl Preferences {
    pub(super) fn import_exclusions_ready(&self, plan: &Plan, cx: &App) -> bool {
        plan.selected_exclusions().is_none_or(|(old, _)| {
            let input = self.fields[11].read(cx);
            !input.is_composing() && input.value().as_ref() == old
        })
    }

    pub(super) fn load_imported_exclusions(
        &self,
        raw: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fields[11].update(cx, |input, cx| input.set_value(raw, w, cx));
    }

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
                    "Скопируйте объект с переключателями или список включённых модулей. Отключение может закрыть вкладки. Код расширений не запускается.",
                    "Copy a settings object or an array of enabled module IDs. Disabling a module may close its tabs. No plugin code is run.",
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
                                    let message = if modules {
                                        s.language.text(
                                            "Нужен объект JSON или массив идентификаторов до 64 КиБ и 512 элементов без повторов.",
                                            "Copy a JSON object or ID array up to 64 KiB and 512 unique entries.",
                                        )
                                    } else {
                                        s.language.text(
                                            "Скопируйте объект JSON до 64 КиБ и 512 полей без повторов.",
                                            "Copy a JSON object up to 64 KiB and 512 unique fields.",
                                        )
                                    };
                                    s.error = format!("{file} · {message}");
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
        if plan.preview.enabled_list && plan.preview.items.is_empty() {
            panel = panel.child(div().text_sm().child(lang.text(
                "В списке нет знакомых встроенных модулей.",
                "No recognized built-in modules in this list.",
            )));
        } else if plan.preview.enabled_list {
            panel = panel.child(div().text_sm().child(lang.text(
                "Список включённых модулей. Чтобы отключить отсутствующий в нём модуль, отметьте его вручную.",
                "Enabled module list. To disable a module missing from this list, select it manually.",
            )));
        }
        for notice in plan
            .closing_files()
            .filter_map(|impact| impact.notice(lang))
        {
            panel = panel.child(div().text_sm().child(notice));
        }
        if plan.disables_web()
            && let Some((_, pages, windows)) = &plan.network_pages
            && *pages > 0
        {
            panel = panel.child(div().text_sm().child(web_notice(lang, *pages, *windows)));
        }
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
                        Change::Exclusions(_) => lang.text(
                            "Список не импортирован. Проверьте пути, выражения и размер списка.",
                            "List not imported. Check paths, regular expressions and list size.",
                        ),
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
            if matches!(after, Change::OtherFiles(true)) {
                let destinations = match (plan.views.explorer, plan.views.quick) {
                    (true, true) => {
                        lang.text("Дерево и быстрый переход", "Explorer and quick switcher")
                    }
                    (true, false) => lang.text("Только дерево", "Explorer only"),
                    (false, true) => lang.text("Только быстрый переход", "Quick switcher only"),
                    (false, false) => lang.text(
                        "После включения дерева или быстрого поиска вложений",
                        "After enabling the explorer or quick attachment search",
                    ),
                };
                panel = panel.child(div().text_xs().text_color(muted).child(format!(
                    "{destinations} · {}", lang.text(
                    "Выберите отдельно, чтобы показать другие типы файлов. Enter покажет расположение файла.",
                    "Select separately to show other file types. Enter reveals their location.",
                ))));
            }
            if matches!(item.before, Change::Exclusions(_)) {
                panel = panel.child(div().text_xs().text_color(muted).child(lang.text(
                    "Выбор заменит весь список исключений для поиска, графа и быстрого перехода. Ранее скрытые файлы могут появиться в выдаче.",
                    "Selecting this replaces all search, graph and quick switcher exclusions. Previously hidden files may reappear.",
                )));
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
                    s.cancel_review("editor");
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
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let Some(plan) = &s.editor_import else { return };
                        if plan.token() != token {
                            return;
                        }
                        if !s.import_exclusions_ready(plan, cx) {
                            s.error = s.language.text(
                                "Сначала сохраните изменения исключений или снимите выбор этого пункта.",
                                "Save your exclusion edits first or deselect this item.",
                            ).into();
                            cx.notify();
                            return;
                        }
                        let filters = plan.selected_exclusions().map(|(_, new)| new.to_owned());
                        s.apply(Setting::ImportEditor(Box::new(plan.clone())), cx);
                        if s.error.is_empty() {
                            if let Some(raw) = filters {
                                s.load_imported_exclusions(raw, w, cx);
                            }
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
