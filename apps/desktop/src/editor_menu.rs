use super::*;
use gpui_component::{
    input::{self, Rope},
    native_menu::NativeMenu,
};

#[derive(PartialEq)]
struct Target {
    id: EntityId,
    source: Rope,
    selections: Vec<(std::ops::Range<usize>, bool)>,
}

#[derive(gpui::Action, Clone, PartialEq, Default)]
#[action(no_json, no_register)]
pub(super) struct Run(Option<(Arc<Target>, hotkeys::Command)>);

pub(super) fn groups(
    field: &EditorState,
    in_table: bool,
) -> impl Iterator<Item = (&'static str, &'static [&'static str])> {
    const GROUPS: &[(&str, &[&str])] = &[
        ("Вставка", &["paste-plain", "paste-image"]),
        (
            "Форматирование",
            &[
                "bold",
                "italic",
                "strike",
                "highlight",
                "inline-code",
                "toggle-comment",
                "toggle-code-block",
                "code-language",
            ],
        ),
        (
            "Парные символы",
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
            &[
                "heading-next",
                "heading-previous",
                "heading-parent",
                "section-next",
                "section-previous",
                "section-select",
                "section-promote",
                "section-demote",
            ],
        ),
        (
            "Абзац",
            &[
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
            "Ссылки",
            &[
                "edit-link",
                "edit-link-caption",
                "toggle-embed",
                "paste-link",
                "remove-link",
                "copy-block-link",
                "copy-block-embed",
                "insert-footnote",
                "inline-footnote",
            ],
        ),
        (
            "Размер изображения",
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
            &[
                "insert-callout",
                "table-insert",
                "table-paste-new",
                "table-convert-tsv",
            ],
        ),
        (
            "Строки",
            &[
                "select-line",
                "move-up",
                "move-down",
                "duplicate-line",
                "insert-line-above",
                "insert-line-below",
                "delete-line",
            ],
        ),
        (
            "Таблица",
            &[
                "table-select-row",
                "table-select-column",
                "table-select-all",
                "table-copy-cells",
                "table-paste-cells",
                "table-clear-cells",
                "table-row-above",
                "table-row-below",
                "table-column-before",
                "table-column-after",
                "table-remove-row",
                "table-remove-column",
            ],
        ),
    ];
    // Only the final group requires a table cell at the current position.
    let count = GROUPS.len() - usize::from(!in_table);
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
    GROUPS[..count]
        .iter()
        .copied()
        .filter(move |(_, ids)| has_embed || ids.first() != Some(&"image-size"))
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
            menu = menu.menu("Перейти к определению", Box::new(input::GoToDefinition));
        }
        if editable && caps.has_code_actions() {
            menu = menu.menu("Действия с кодом", Box::new(input::ToggleCodeActions));
        }
        menu = menu
            .menu_with_disabled(
                "Вырезать",
                !editable || !caps.is_copyable(),
                Box::new(input::Cut),
            )
            .menu_with_disabled("Копировать", !caps.is_copyable(), Box::new(input::Copy))
            .menu_with_disabled("Вставить", !editable, Box::new(input::Paste));
        if !editable {
            return menu
                .separator()
                .menu("Выделить всё", Box::new(input::SelectAll));
        }
        let target = Arc::new(Target {
            id,
            source: field.committed_text().clone(),
            selections: field.selections(),
        });
        for (index, (title, ids)) in groups(field, t.live.in_cell(field)).enumerate() {
            let mut sub = NativeMenu::new();
            for id in ids {
                if let Some(&command) = hotkeys::COMMANDS.iter().find(|c| c.id == *id) {
                    let label = command.label(&d.workspace);
                    let label = label
                        .strip_prefix("Таблица · ")
                        .unwrap_or(&label)
                        .to_owned();
                    let action = Box::new(Run(Some((target.clone(), command))));
                    if index == 0 {
                        menu = menu.menu(label, action);
                    } else {
                        sub = sub.menu(label, action);
                    }
                }
            }
            if index == 0 {
                menu = menu
                    .separator()
                    .menu("Выделить всё", Box::new(input::SelectAll))
                    .separator();
            } else {
                menu = menu.submenu(title, sub);
            }
        }
        menu
    }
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
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return Err("Текст или выделение изменилось. Откройте меню заново".into());
        }
        self.format_note(id, &command.action(), w, cx)
    }
}
