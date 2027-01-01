use super::*;
mod code;
mod pane;
pub(crate) use code::{
    heading_jump, linked_action, linked_groups, linked_menu, pane_selection, readonly_action,
    run_readonly, show_inline_target,
};
use gpui_component::{
    input::{self, Rope},
    native_menu::NativeMenu,
};
pub(crate) use pane::{PaneCommand, pane_menu};

#[derive(PartialEq)]
struct Target {
    id: EntityId,
    source: Rope,
    selection_epoch: u64,
    history: [Option<Arc<()>>; 2],
    selections: Vec<(std::ops::Range<usize>, bool)>,
}

#[derive(gpui::Action, Clone, PartialEq, Default)]
#[action(no_json, no_register)]
pub(super) struct Run(Option<(Arc<Target>, hotkeys::Command)>);

pub(super) fn callouts(field: &EditorState) -> Option<vault::CalloutContext> {
    let selections = field.selections();
    let text = field.committed_text();
    // Reject ordinary prose without materializing the document. For quoted
    // lines use the same Markdown masks and caret ownership as the edit.
    for (range, reversed) in &selections {
        let at = if *reversed { range.start } else { range.end };
        if at > text.len() {
            return None;
        }
        let row = text.byte_to_line_idx(at, ropey::LineType::LF);
        let mut start = text.line_to_byte_idx(row, ropey::LineType::LF);
        if !*reversed && !range.is_empty() && at == start && row > 0 {
            start = text.line_to_byte_idx(row - 1, ropey::LineType::LF);
        }
        if text.slice(start..).chars().take(4).find(|c| *c != ' ') != Some('>') {
            return None;
        }
    }
    vault::callout_context(&field.value(), &selections)
}

pub(super) fn groups(
    lang: vault::UiLanguage,
    field: &EditorState,
    in_table: bool,
    has_callouts: bool,
    history: [bool; 2],
    prefs: &vault::Workspace,
) -> impl Iterator<Item = (&'static str, Vec<&'static str>)> + use<> {
    let composer = Cmd::RenameHeadingAcrossNotes
        .disabled_module(prefs)
        .is_none();
    let bases = Cmd::InsertBaseBlock.disabled_module(prefs).is_none();
    const GROUPS: &[(&str, &str, &[&str])] = &[
        (
            "Вставка",
            "Paste",
            &[
                "paste-clipboard",
                "paste-plain",
                "paste-html",
                "paste-image",
                "attach-file",
            ],
        ),
        (
            "Тип выноски",
            "Callout type",
            &[
                "callout-note",
                "callout-abstract",
                "callout-info",
                "callout-todo",
                "callout-tip",
                "callout-success",
                "callout-question",
                "callout-warning",
                "callout-failure",
                "callout-danger",
                "callout-bug",
                "callout-example",
                "callout-quote",
                "callout-select",
            ],
        ),
        (
            "Сворачивание выноски",
            "Callout folding",
            &["callout-expanded", "callout-collapsed", "callout-fixed"],
        ),
        (
            "Форматирование",
            "Formatting",
            &[
                "bold",
                "italic",
                "strike",
                "highlight",
                "inline-code",
                "toggle-comment",
                "insert-inline-math",
                "insert-display-math",
                "insert-toc",
                "insert-mermaid",
                "insert-query",
                "insert-base-block",
                "toggle-code-block",
                "code-language",
                "select-code-block",
                "copy-code-block",
            ],
        ),
        (
            "Парные символы",
            "Paired characters",
            &[
                "surround-round",
                "surround-square",
                "surround-braces",
                "surround-double",
                "surround-single",
                "surround-angle",
                "surround-backtick",
            ],
        ),
        (
            "Раздел",
            "Section",
            &[
                "rename-heading",
                "heading-next",
                "heading-previous",
                "heading-parent",
                "section-next",
                "section-previous",
                "section-select",
                "section-select-body",
                "section-copy",
                "section-copy-body",
                "rename-heading-local",
                "section-move-up",
                "section-move-down",
                "section-promote",
                "section-demote",
            ],
        ),
        (
            "Абзац",
            "Paragraph",
            &[
                "heading-0",
                "heading-1",
                "heading-2",
                "heading-3",
                "heading-4",
                "heading-5",
                "heading-6",
                "quote",
            ],
        ),
        (
            "Список",
            "List",
            &[
                "list-enter",
                "list-continue",
                "list-backspace",
                "list-indent",
                "list-outdent",
                "bullet-list",
                "numbered-list",
                "task",
                "renumber-list",
            ],
        ),
        (
            "Задачи",
            "Tasks",
            &[
                "task-complete",
                "task-reopen",
                "task-toggle-existing",
                "task-next-open",
                "task-previous-open",
                "task-select-open",
                "task-next-done",
                "task-previous-done",
                "task-select-done",
                "task-next-custom",
                "task-previous-custom",
                "task-select-custom",
                "task-select-statuses",
            ],
        ),
        (
            "Ссылки",
            "Links",
            &[
                "edit-link",
                "insert-wikilink",
                "insert-embed",
                "insert-tag",
                "select-link",
                "link-next",
                "link-previous",
                "tag-next",
                "tag-previous",
                "edit-link-caption",
                "remove-wiki-alias",
                "toggle-embed",
                "paste-link",
                "remove-link",
                "copy-section-uri",
                "copy-block-uri",
                "copy-section-obsidian-uri",
                "copy-block-obsidian-uri",
                "copy-block-link",
                "copy-block-embed",
                "insert-footnote",
                "inline-footnote",
                "define-footnote",
                "select-footnote-labels",
                "rename-footnote",
                "footnote-to-inline",
                "footnote-to-end",
            ],
        ),
        (
            "Размер изображения",
            "Image size",
            &[
                "image-size",
                "image-width-240",
                "image-width-480",
                "image-width-720",
                "image-size-reset",
            ],
        ),
        (
            "Вставить блок",
            "Insert block",
            &[
                "insert-horizontal-rule",
                "insert-callout",
                "table-insert",
                "table-size",
                "table-paste-new",
                "table-convert-tsv",
            ],
        ),
        (
            "Выделение",
            "Selection",
            &[
                "copy-selection",
                "cut-selection",
                "find-in-selection",
                "find-in-body",
                "select-next-occurrence",
                "select-prev-occurrence",
                "skip-occurrence",
                "skip-prev-occurrence",
                "select-all-occurrences",
                "cursor-next",
                "cursor-previous",
                "cursor-above",
                "cursor-below",
                "match-bracket",
                "expand-brackets",
                "split-selection-lines",
                "cursor-line-starts",
                "cursor-line-ends",
                "reverse-selections",
                "keep-primary",
                "undo-selection",
                "redo-selection",
            ],
        ),
        (
            "Отступы",
            "Indentation",
            &[
                "indent-lines",
                "outdent-lines",
                "indent-to-spaces",
                "indent-to-tabs",
            ],
        ),
        (
            "Регистр текста",
            "Text case",
            &["case-upper", "case-lower", "case-capitalize", "case-invert"],
        ),
        (
            "Строки",
            "Lines",
            &[
                "select-line",
                "copy-line",
                "cut-line",
                "paste-lines",
                "move-up",
                "move-down",
                "duplicate-line",
                "insert-line-above",
                "insert-line-below",
                "join-lines",
                "sort-lines-ascending",
                "sort-lines-descending",
                "reverse-lines",
                "unique-lines",
                "delete-line",
            ],
        ),
        (
            "Таблица",
            "Table",
            &[
                "table-select-row",
                "table-select-column",
                "table-select-all",
                "table-cut-cells",
                "table-copy-cells",
                "table-copy-all",
                "table-copy-text",
                "table-copy-html",
                "table-copy-all-text",
                "table-copy-all-html",
                "table-paste-cells",
                "table-paste-transposed",
                "table-repeat-cells",
                "table-replace-text",
                "table-prepend-text",
                "table-append-text",
                "table-cell-break",
                "table-next-down",
                "table-fill-down",
                "table-fill-up",
                "table-fill-right",
                "table-fill-left",
                "table-clear-cells",
                "table-transpose",
                "table-delete",
            ],
        ),
        (
            "Строки таблицы",
            "Table rows",
            &[
                "table-row-above",
                "table-row-below",
                "table-append-row",
                "table-row-up",
                "table-row-down",
                "table-duplicate-row",
                "table-copy-row",
                "table-copy-row-text",
                "table-copy-row-html",
                "table-clear-row",
                "table-remove-row",
            ],
        ),
        (
            "Столбцы таблицы",
            "Table columns",
            &[
                "table-column-before",
                "table-column-after",
                "table-append-column",
                "table-sort-ascending",
                "table-sort-descending",
                "table-sort-visible-ascending",
                "table-sort-visible-descending",
                "table-column-left",
                "table-column-right",
                "table-duplicate-column",
                "table-copy-column",
                "table-copy-column-text",
                "table-copy-column-html",
                "table-align-default",
                "table-align-left",
                "table-align-center",
                "table-align-right",
                "table-clear-column",
                "table-remove-column",
            ],
        ),
    ];
    // The final three groups require a table cell at the current position.
    let count = if in_table {
        GROUPS.len()
    } else {
        GROUPS.len() - 3
    };
    // Avoid parsing the whole note when opening the menu. The core validates
    // the precise embed, file extension and all selections on dispatch.
    let text = field.text();
    let row = text.byte_to_line_idx(field.selected_range().start, ropey::LineType::LF);
    let start = text.line_to_byte_idx(row, ropey::LineType::LF);
    let mut bang = false;
    let has_embed = text
        .slice(start..)
        .chars()
        .take_while(|c| *c != '\n')
        .any(|c| {
            let found = bang && c == '[';
            bang = c == '!';
            found
        });
    let local: &'static [&'static str] = match history {
        [true, true] => &["undo-link-only", "redo-link-only"],
        [true, false] => &["undo-link-only"],
        [false, true] => &["redo-link-only"],
        _ => &[],
    };
    let copyable = field.is_copyable();
    GROUPS[..count]
        .iter()
        .copied()
        .map(move |(ru, en, ids)| {
            let ids = if !composer && ids.first() == Some(&"rename-heading") {
                &ids[1..]
            } else if !copyable && ids.starts_with(&["copy-selection", "cut-selection"]) {
                &ids[3..]
            } else {
                ids
            };
            (lang.text(ru, en), ids)
        })
        .filter(move |(_, ids)| has_callouts || !ids[0].starts_with("callout-"))
        .filter(move |(_, ids)| has_embed || ids.first() != Some(&"image-size"))
        .chain((!local.is_empty()).then_some((lang.text("История ссылок", "Link history"), local)))
        .map(move |(title, ids)| {
            (
                title,
                ids.iter()
                    .copied()
                    .filter(|id| bases || *id != "insert-base-block")
                    .collect(),
            )
        })
}

pub(super) fn builder(
    desk: WeakEntity<Desk>,
    id: EntityId,
) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu {
    move |menu, _, cx| {
        let Some(parent) = desk.upgrade() else {
            return menu;
        };
        let d = parent.read(cx);
        let lang = d.appearance.language;
        let Some(t) = d.tabs.iter().find(|t| t.e.entity_id() == id) else {
            return menu;
        };
        let field = t.e.read(cx);
        let caps = field.context_menu_capabilities();
        let editable =
            caps.is_editable() && !t.opening && t.conflict.is_none() && !field.is_composing();
        let mut menu = if editable {
            input::spelling_context_menu(menu, field.context_menu_misspelling(cx).as_ref())
        } else {
            menu
        };
        if caps.has_definition() {
            menu = menu.menu(
                lang.text("Перейти к определению", "Go to definition"),
                Box::new(input::GoToDefinition),
            );
        }
        if editable && caps.has_code_actions() {
            menu = menu.menu(
                lang.text("Действия с кодом", "Code actions"),
                Box::new(input::ToggleCodeActions),
            );
        }
        let lines = !caps.has_selection()
            && !caps.is_masked()
            && !t.opening
            && t.conflict.is_none()
            && !field.is_composing();
        let copyable = caps.is_copyable() || lines;
        menu = menu
            .menu_with_disabled(
                if lines {
                    lang.text("Вырезать строку", "Cut line")
                } else {
                    lang.text("Вырезать", "Cut")
                },
                !editable || !copyable,
                Box::new(input::Cut),
            )
            .menu_with_disabled(
                if lines {
                    lang.text("Копировать строку", "Copy line")
                } else {
                    lang.text("Копировать", "Copy")
                },
                !copyable,
                Box::new(input::Copy),
            )
            .menu_with_disabled(
                lang.text("Вставить", "Paste"),
                !editable,
                Box::new(input::Paste),
            );
        if !editable {
            return menu.separator().menu(
                lang.text("Выделить всё", "Select all"),
                Box::new(input::SelectAll),
            );
        }
        let target = snapshot(d, t, field, cx);
        markdown_menu(menu, d, t, field, &target, true, |command| {
            Box::new(Run(Some((target.clone(), command))))
        })
    }
}

fn snapshot(d: &Desk, t: &Tab, field: &EditorState, cx: &App) -> Arc<Target> {
    Arc::new(Target {
        id: t.e.entity_id(),
        source: field.committed_text().clone(),
        history: [true, false].map(|undo| {
            d.paired_step(t, undo, cx)
                .and_then(|(key, _)| key.upgrade())
        }),
        selection_epoch: field.selection_epoch(),
        selections: field.selections(),
    })
}

fn markdown_menu(
    mut menu: NativeMenu,
    d: &Desk,
    t: &Tab,
    field: &EditorState,
    target: &Target,
    select_all: bool,
    action: impl Fn(hotkeys::Command) -> Box<dyn gpui::Action>,
) -> NativeMenu {
    let lang = d.appearance.language;
    let context = callouts(field);
    for (index, (title, ids)) in groups(
        lang,
        field,
        t.live.in_cell(field),
        context.is_some(),
        target.history.each_ref().map(Option::is_some),
        &d.workspace,
    )
    .enumerate()
    {
        let mut sub = NativeMenu::new();
        for id in &ids {
            // The native editor menu already has Cut and Copy at the top.
            if select_all && matches!(*id, "copy-selection" | "cut-selection" | "paste-clipboard") {
                continue;
            }
            if let Some(&command) = hotkeys::COMMANDS.iter().find(|c| c.id == *id) {
                let label = command.label(&d.workspace, d.appearance.language);
                let label = label
                    .strip_prefix(lang.text("Таблица · ", "Table · "))
                    .or_else(|| label.strip_prefix(lang.text("Выноска · ", "Callout · ")))
                    .unwrap_or(&label);
                let label = match (context, command.action()) {
                    (Some(info), Cmd::Callout(mode)) if info.flag == Some(mode) => {
                        format!("✓ {label}")
                    }
                    (Some(_), Cmd::Callout(kind)) if !matches!(kind, "select" | "+" | "-" | "") => {
                        format!("{}  {label}", vault::callout_icon(kind))
                    }
                    _ => label.to_owned(),
                };
                let action = action(command);
                if index == 0 {
                    menu = menu.menu(label, action);
                } else {
                    sub = sub.menu(label, action);
                }
            }
        }
        if index == 0 {
            if select_all {
                menu = menu.separator().menu(
                    lang.text("Выделить всё", "Select all"),
                    Box::new(input::SelectAll),
                );
            }
            menu = menu.separator();
        } else {
            menu = menu.submenu(title, sub);
        }
    }
    menu
}

impl Desk {
    pub(super) fn run_editor_menu(
        &mut self,
        id: EntityId,
        action: &Run,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let Some((target, command)) = &action.0 else {
            return Ok(());
        };
        let t = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id)
            .ok_or("Заметка закрыта")?;
        let field = t.e.read(cx);
        if target.id != id
            || t.opening
            || t.conflict.is_some()
            || !field.is_editable()
            || field.is_composing()
            || field.committed_text() != &target.source
            || field.selections() != target.selections
            || (matches!(command.action(), Cmd::SelectionHistory(_))
                && field.selection_epoch() != target.selection_epoch)
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return Err("Текст или выделение изменилось. Откройте меню заново".into());
        }
        if let Cmd::LocalLinkHistory(undo) = command.action() {
            let expected = target.history[usize::from(!undo)].as_ref();
            if !expected.is_some_and(|key| {
                self.paired_step(t, undo, cx)
                    .is_some_and(|(next, _)| next.as_ptr() == Arc::as_ptr(key))
            }) {
                return Err("История редактора изменилась. Откройте меню заново".into());
            }
        }
        self.format_note(id, &command.action(), w, cx)
    }
}
