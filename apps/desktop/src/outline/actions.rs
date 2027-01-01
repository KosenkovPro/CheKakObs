use super::*;
use gpui_component::{input::Rope, menu::PopupMenu};
use vault::SectionAction;

pub(super) const ACTIONS: &[(&str, &str, &str)] = &[
    (
        "copyLink",
        "Копировать ссылку на заголовок",
        "Copy heading link",
    ),
    (
        "copyWiki",
        "Копировать вики-ссылку на заголовок",
        "Copy heading wikilink",
    ),
    (
        "copyMarkdown",
        "Копировать Markdown-ссылку на заголовок",
        "Copy Markdown heading link",
    ),
    (
        "copyObsidianUri",
        "Копировать URI раздела Obsidian",
        "Copy Obsidian section URI",
    ),
    (
        "copyUri",
        "Копировать URI раздела CheKakObs",
        "Copy CheKakObs section URI",
    ),
    (
        "copyEmbed",
        "Копировать ссылку для встраивания",
        "Copy embed link",
    ),
    (
        "copySection",
        "Копировать раздел с подразделами",
        "Copy section with subsections",
    ),
    (
        "copyBody",
        "Копировать содержимое без заголовка",
        "Copy contents without heading",
    ),
    (
        "copyOutline",
        "Копировать список заголовков",
        "Copy heading list",
    ),
    (
        "copyToc",
        "Копировать оглавление со ссылками",
        "Copy linked table of contents",
    ),
    (
        "selectSection",
        "Выделить раздел с подразделами",
        "Select section with subsections",
    ),
    (
        "selectBody",
        "Выделить содержимое без заголовка",
        "Select contents without heading",
    ),
    (
        "extractSection",
        "Извлечь раздел в заметку…",
        "Extract section into note…",
    ),
    (
        "extractBody",
        "Извлечь содержимое без заголовка…",
        "Extract contents without heading…",
    ),
    (
        "renameHeading",
        "Переименовать заголовок и обновить ссылки…",
        "Rename heading and update links…",
    ),
    (
        "renameHeadingLocal",
        "Переименовать из буфера со ссылками в этой заметке",
        "Rename from clipboard with links in this note",
    ),
    ("moveUp", "Переместить раздел выше", "Move section up"),
    ("moveDown", "Переместить раздел ниже", "Move section down"),
    ("promote", "Повысить уровень раздела", "Promote section"),
    ("demote", "Понизить уровень раздела", "Demote section"),
    (
        "clearHeading",
        "Снять оформление заголовка",
        "Remove heading formatting",
    ),
];

pub(super) fn available(
    editable: bool,
    composer: bool,
) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    ACTIONS.iter().copied().filter(move |(op, _, _)| {
        (op.starts_with("copy") || editable)
            && (composer || !(op.starts_with("extract") || *op == "renameHeading"))
    })
}

#[derive(Clone)]
pub(crate) struct Target {
    pub(super) owner: EntityId,
    pub(super) token: Arc<()>,
    pub(super) window: Option<AnyWindowHandle>,
}

impl Tree {
    // Folded and filtered descendants must constrain both menus and drag targets.
    pub(crate) fn max_section_level(&self, i: usize) -> usize {
        let root = &self.headings[i];
        let mut max = 6;
        for h in self.headings[i..].iter().take_while(|h| h.row < root.end) {
            let cap = if h.underline.is_some_and(|row| row > h.row + 1) {
                2
            } else {
                6
            };
            max = max.min(cap + root.level - h.level);
        }
        max
    }
}

pub(super) fn level_menus(
    tree: &Tree,
    i: usize,
    lang: vault::UiLanguage,
) -> [(bool, &'static str, usize); 2] {
    let max = tree.max_section_level(i);
    [
        (false, lang.text("Уровень заголовка", "Heading level"), 6),
        (
            true,
            lang.text(
                "Уровень раздела с подразделами",
                "Section and subsection levels",
            ),
            max,
        ),
    ]
}

impl Target {
    pub(crate) fn from_menu(origin: &mark_edit::Heading, d: &Desk, cx: &App) -> Option<Self> {
        let (owner, token, window) = match origin {
            mark_edit::Heading::Main(id, token) => (*id, token, None),
            mark_edit::Heading::Window { window, token, .. } => (
                d.rail_source(*window, token, cx)?.e.entity_id(),
                token,
                Some(*window),
            ),
        };
        Some(Self {
            owner,
            token: token.clone(),
            window,
        })
    }

    fn source<'a>(&self, d: &'a Desk, w: &Window, cx: &App) -> Option<(&'a Tab, Rope, &'a Tree)> {
        if let Some(h) = self.window {
            if h != w.window_handle() {
                return None;
            }
            let t = d.rail_source(h, &self.token, cx)?;
            if t.e.entity_id() != self.owner {
                return None;
            }
            Some((
                t,
                t.e.read(cx).committed_text().clone(),
                d.window_outline_tree(h)?,
            ))
        } else {
            if !d.outline_valid(self.owner, &self.token, cx) {
                return None;
            }
            let t = d.panel_note(RightTab::Outline)?;
            Some((t, d.live_outline(self.owner, cx)?.text.clone(), &t.outline))
        }
    }

    pub(super) fn editable(&self, d: &Desk, w: &Window, cx: &App) -> bool {
        let Some((t, _, _)) = self.source(d, w, cx) else {
            return false;
        };
        !t.opening
            && t.conflict.is_none()
            && !t.picture_paste.pending()
            && t.e.read(cx).is_editable()
            && !t.e.read(cx).is_composing()
            && if self.window.is_some() {
                popout::selected_note(d, w, cx, self.owner, false)
            } else {
                !d.preview()
                    && t.popout.is_none()
                    && d.selected_link(false).is_none()
                    && d.visible_note()
                        .is_some_and(|active| active.e.entity_id() == self.owner)
            }
    }

    pub(crate) fn menu(
        &self,
        mut menu: PopupMenu,
        d: &Desk,
        desk: &WeakEntity<Desk>,
        row: usize,
        w: &Window,
        cx: &App,
    ) -> PopupMenu {
        let editable = self.editable(d, w, cx);
        for (op, ru, en) in available(editable, d.workspace.composer) {
            let label = d.appearance.language.text(ru, en);
            let target = self.clone();
            let desk = desk.clone();
            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if let Err(message) = target.run(d, row, op, w, cx) {
                        d.status = message;
                        cx.notify();
                    }
                });
            }));
        }
        menu
    }

    pub(crate) fn level_menu(
        &self,
        menu: PopupMenu,
        desk: &WeakEntity<Desk>,
        row: usize,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let Some(entity) = desk.upgrade() else {
            return menu;
        };
        let d = entity.read(cx);
        if !self.editable(d, w, cx) {
            return menu;
        }
        let Some((_, _, tree)) = self.source(d, w, cx) else {
            return menu;
        };
        let Ok(i) = tree.headings.binary_search_by_key(&row, |h| h.row) else {
            return menu;
        };
        let current = tree.headings[i].level;
        let lang = d.appearance.language;
        let mut menu = menu;
        for (section, heading, max) in level_menus(tree, i, lang) {
            let target = self.clone();
            let desk = desk.clone();
            menu = menu.submenu(heading, w, cx, move |mut sub, _, _| {
                for level in 1..=max {
                    let check = if level == current { "✓  " } else { "" };
                    let title = format!("{check}{} {level}", lang.text("Заголовок", "Heading"));
                    let target = target.clone();
                    let desk = desk.clone();
                    sub = sub.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                        let _ = desk.update(cx, |d, cx| {
                            if let Err(message) = target.set_level(d, row, (level, section), w, cx)
                            {
                                d.status = message;
                                cx.notify();
                            }
                        });
                    }));
                }
                sub
            });
        }
        menu
    }

    pub(super) fn set_level(
        &self,
        d: &mut Desk,
        row: usize,
        (level, section): (usize, bool),
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<bool> {
        use vault::LineStyle::*;
        if d.jump_busy(cx)
            || d.mcp_dialog_open()
            || cx.has_active_drag()
            || !self.editable(d, w, cx)
        {
            return Err(d
                .appearance
                .language
                .text("Редактор недоступен", "Editor unavailable")
                .into());
        }
        let (_, _, tree) = self.source(d, w, cx).ok_or("Оглавление изменилось")?;
        let i = tree
            .headings
            .binary_search_by_key(&row, |h| h.row)
            .map_err(|_| "Заголовок не найден")?;
        let style = match level {
            1 => H1,
            2 => H2,
            3 => H3,
            4 => H4,
            5 => H5,
            6 => H6,
            _ => return Err("Выберите уровень 1–6".into()),
        };
        // The editor commands toggle. Setting an explicit level must be idempotent.
        if tree.headings[i].level == level {
            return Ok(false);
        }
        if section {
            d.outline_section(self.owner, row, SectionAction::SetLevel(level), w, cx)?;
        } else {
            d.format_outline_heading(self.owner, row, style, w, cx)?;
        }
        Ok(true)
    }

    pub(super) fn document(
        &self,
        d: &Desk,
        query: &str,
        linked: bool,
        w: &Window,
        cx: &App,
    ) -> vault::Result<String> {
        let (t, _, tree) = self.source(d, w, cx).ok_or("Оглавление изменилось")?;
        d.v.clipboard_outline(
            &t.n.path,
            &tree.headings,
            None,
            query,
            linked.then_some(d.workspace.links.markdown),
        )
    }

    pub(super) fn copy_document(
        &self,
        d: &mut Desk,
        query: &str,
        linked: bool,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        if d.jump_busy(cx) || d.mcp_dialog_open() || cx.has_active_drag() {
            return Err("Завершите текущую операцию".into());
        }
        let value = self.document(d, query, linked, w, cx)?;
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        d.status = d
            .appearance
            .language
            .text("Оглавление скопировано", "Outline copied")
            .into();
        cx.notify();
        Ok(())
    }

    pub(super) fn extract(
        &self,
        d: &Desk,
        row: usize,
        op: &str,
        w: &Window,
        cx: &App,
    ) -> vault::Result<String> {
        let (t, text, tree) = self.source(d, w, cx).ok_or("Оглавление изменилось")?;
        let i = tree
            .headings
            .binary_search_by_key(&row, |h| h.row)
            .map_err(|_| "Заголовок не найден")?;
        let heading = &tree.headings[i];
        let value = match op {
            "copyLink" | "copyWiki" | "copyMarkdown" | "copyEmbed" | "copyUri"
            | "copyObsidianUri" => {
                let text = text.to_string();
                let mark = vault::Bookmark::heading(&t.n.path, &text, row)?;
                if mark.row(&text)? as usize != row {
                    return Err("Ссылка ведёт к другому заголовку".into());
                }
                if matches!(op, "copyUri" | "copyObsidianUri") {
                    if t.opening || t.conflict.is_some() || t.e.read(cx).is_composing() {
                        return Err("Завершите ввод и проверьте состояние заметки".into());
                    }
                    return d
                        .v
                        .saved_fragment_uri_for(&mark, &text, op == "copyObsidianUri");
                }
                let markdown = match op {
                    "copyMarkdown" => true,
                    "copyWiki" => false,
                    _ => d.workspace.links.markdown,
                };
                let link = d.v.clipboard_fragment(&mark, &text, markdown)?;
                if op == "copyEmbed" {
                    format!("!{link}")
                } else {
                    link
                }
            }
            "copyOutline" | "copyToc" => d.v.clipboard_outline(
                &t.n.path,
                &tree.headings,
                Some(i),
                "",
                (op == "copyToc").then_some(d.workspace.links.markdown),
            )?,
            "copyBody" | "copySection" => {
                let first = if op == "copyBody" {
                    heading.underline.unwrap_or(row) + 1
                } else {
                    row
                };
                if first >= heading.end
                    || first > text.byte_to_line_idx(text.len(), ropey::LineType::LF)
                {
                    return Err("В разделе нет текста после заголовка".into());
                }
                let start = text.line_to_byte_idx(first, ropey::LineType::LF);
                let end = if heading.end > text.byte_to_line_idx(text.len(), ropey::LineType::LF) {
                    text.len()
                } else {
                    text.line_to_byte_idx(heading.end, ropey::LineType::LF)
                };
                if start >= end {
                    return Err("В разделе нет текста после заголовка".into());
                }
                text.slice(start..end).to_string()
            }
            _ => return Err("Неизвестный формат раздела".into()),
        };
        Ok(value)
    }

    pub(super) fn run(
        &self,
        d: &mut Desk,
        row: usize,
        op: &str,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        if d.jump_busy(cx) || d.mcp_dialog_open() || cx.has_active_drag() {
            return Err("Завершите текущую операцию".into());
        }
        if !op.starts_with("copy") {
            let (_, _, tree) = self.source(d, w, cx).ok_or("Оглавление изменилось")?;
            if tree.headings.binary_search_by_key(&row, |h| h.row).is_err() {
                return Err("Заголовок не найден".into());
            }
            if !self.editable(d, w, cx) {
                return Err(d
                    .appearance
                    .language
                    .text(
                        "Откройте заметку в режиме редактирования",
                        "Open the note in editing mode",
                    )
                    .into());
            }
            if matches!(op, "extractSection" | "extractBody" | "renameHeading") {
                if !d.workspace.composer {
                    return Err(d
                        .appearance
                        .language
                        .text("Включите компоновщик заметок", "Enable Note Composer")
                        .into());
                }
                let action = if op == "extractBody" {
                    SectionAction::SelectBody
                } else {
                    SectionAction::Select
                };
                let title = tree
                    .headings
                    .iter()
                    .find(|h| h.row == row)
                    .ok_or("Заголовок не найден")?
                    .title
                    .clone();
                let rename = (op == "renameHeading").then_some(row);
                if rename.is_none() {
                    d.outline_section(self.owner, row, action, w, cx)?;
                }
                return d.compose_outline(self.owner, self.window, title, rename, w, cx);
            }
            if op == "renameHeadingLocal" {
                return d.rename_outline_heading(self.owner, row, None, w, cx);
            }
            if op == "clearHeading" {
                return d.format_outline_heading(
                    self.owner,
                    row,
                    vault::LineStyle::ClearHeading,
                    w,
                    cx,
                );
            }
            let action = match op {
                "selectSection" => SectionAction::Select,
                "selectBody" => SectionAction::SelectBody,
                "moveUp" => SectionAction::MoveUp,
                "moveDown" => SectionAction::MoveDown,
                "promote" => SectionAction::Promote,
                "demote" => SectionAction::Demote,
                _ => return Err("Неизвестная команда раздела".into()),
            };
            return d.outline_section(self.owner, row, action, w, cx);
        }
        let value = self.extract(d, row, op, w, cx)?;
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        d.status = d.appearance.language.text("Скопировано", "Copied").into();
        cx.notify();
        Ok(())
    }
}

impl Desk {
    pub(crate) fn outline_copy_menu(
        &self,
        owner: EntityId,
        token: Arc<()>,
        window: Option<AnyWindowHandle>,
        input: &Entity<InputState>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        use gpui_component::{
            button::{Button, ButtonVariants},
            menu::DropdownMenu,
        };
        let lang = self.appearance.language;
        let desk = cx.weak_entity();
        let target = Target {
            owner,
            token,
            window,
        };
        let input = input.clone();
        Button::new("outline-copy-menu")
            .ghost()
            .label("⋯")
            .tooltip(lang.text("Копировать структуру заметки", "Copy note outline"))
            .dropdown_menu(move |mut menu, _, cx| {
                let query = input.read(cx).value().trim().to_lowercase();
                for (filtered, linked, ru, en) in [
                    (false, false, "Все заголовки", "All headings"),
                    (
                        false,
                        true,
                        "Всё оглавление со ссылками",
                        "Full linked table of contents",
                    ),
                    (
                        true,
                        false,
                        "Совпадения с родителями",
                        "Matches with parents",
                    ),
                    (
                        true,
                        true,
                        "Совпадения с родителями и ссылками",
                        "Linked matches with parents",
                    ),
                ] {
                    if filtered && query.is_empty() {
                        continue;
                    }
                    let target = target.clone();
                    let desk = desk.clone();
                    let input = input.clone();
                    let query = query.clone();
                    menu = menu.item(PopupMenuItem::new(lang.text(ru, en)).on_click(
                        move |_, w, cx| {
                            let _ = desk.update(cx, |d, cx| {
                                if input.read(cx).is_composing()
                                    || (filtered
                                        && input.read(cx).value().trim().to_lowercase() != query)
                                {
                                    return;
                                }
                                let query = if filtered { query.as_str() } else { "" };
                                if let Err(message) = target.copy_document(d, query, linked, w, cx)
                                {
                                    d.status = message;
                                    cx.notify();
                                }
                            });
                        },
                    ));
                }
                menu
            })
    }
}
