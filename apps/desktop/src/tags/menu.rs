use super::*;
use gpui_component::menu::PopupMenu;

#[derive(Clone, Copy)]
pub(super) enum CopyAs {
    Tag,
    Name,
    Query,
    Markdown,
    Uri,
    Obsidian,
}

impl CopyAs {
    pub(super) fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "tag" => Self::Tag,
            "name" => Self::Name,
            "query" => Self::Query,
            "markdown" => Self::Markdown,
            "uri" => Self::Uri,
            "obsidianUri" => Self::Obsidian,
            _ => return None,
        })
    }

    fn key(self) -> &'static str {
        match self {
            Self::Tag => "tag",
            Self::Name => "name",
            Self::Query => "query",
            Self::Markdown => "markdown",
            Self::Uri => "uri",
            Self::Obsidian => "obsidianUri",
        }
    }

    pub(super) fn text(self, desk: &Desk, name: &str, exact: bool) -> Result<String, &'static str> {
        let term = tag_query("", name, false, exact);
        let text = match self {
            Self::Name => name.to_owned(),
            Self::Tag => format!("#{name}"),
            Self::Query => term,
            Self::Markdown => {
                vault::query_markdown(&term, false).map_err(|_| "Cannot format tag query")?
            }
            Self::Uri | Self::Obsidian => desk
                .v
                .search_uri(&term, false, matches!(self, Self::Obsidian))
                .map_err(|_| "Cannot format search URI")?,
        };
        Ok(text)
    }
}

#[derive(Clone)]
enum Action {
    Rename,
    Move,
    Bookmark(bool, String),
    Search(bool, bool),
    Copy(CopyAs, bool),
    Subtree(bool),
}

#[derive(Clone)]
pub(super) struct Target {
    pub desk: WeakEntity<Desk>,
    pub window: Option<WindowId>,
    pub stamp: Arc<()>,
    pub index: usize,
}

impl Target {
    fn item(&self, menu: PopupMenu, title: &'static str, action: Action) -> PopupMenu {
        let target = self.clone();
        menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
            let target = target.clone();
            let action = action.clone();
            w.defer(cx, move |w, cx| {
                let _ = target.desk.update(cx, |desk, cx| {
                    let window = target.window;
                    if window.is_some_and(|id| id != w.window_handle().window_id())
                        || !desk.tag_current(window, &target.stamp)
                        || desk.mcp_dialog_open()
                        || desk.jump_busy(cx)
                        || cx.has_active_drag()
                    {
                        return;
                    }
                    let Some(view) = desk
                        .tags
                        .as_ref()
                        .filter(|p| !p.loading)
                        .and_then(|p| p.view(window))
                    else {
                        return;
                    };
                    if view.filter.input.as_ref().is_some_and(|q| {
                        q.read(cx).is_composing()
                            || q.read(cx).value().as_ref() != view.filter.query
                    }) {
                        return;
                    }
                    let Some(row) = view
                        .rows
                        .get(target.index)
                        .filter(|_| target.index < view.limit)
                    else {
                        return;
                    };
                    let name = row.name.clone();
                    match action {
                        Action::Rename | Action::Move => {
                            desk.begin_tag_edit(
                                window,
                                name,
                                matches!(action, Action::Move),
                                None,
                                w,
                                cx,
                            );
                        }
                        Action::Bookmark(exact, stamp) => {
                            if desk.bookmark_tag(&name, exact, &stamp, w, cx).is_err() {
                                desk.status = desk
                                    .appearance
                                    .language
                                    .text(
                                        "Закладки изменились или заняты. Откройте меню заново",
                                        "Bookmarks changed or busy. Reopen the menu",
                                    )
                                    .into();
                                cx.notify();
                            }
                        }
                        Action::Copy(format, exact) => {
                            if let Ok(text) = format.text(desk, &name, exact) {
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            } else {
                                desk.status = desk
                                    .appearance
                                    .language
                                    .text("Не удалось скопировать запрос", "Could not copy query")
                                    .into();
                                cx.notify();
                            }
                        }
                        Action::Subtree(fold) if row.branch => {
                            let tool = Tool::Subtree(row.key.clone(), fold);
                            desk.tag_tool(window, &target.stamp, tool, cx);
                        }
                        Action::Search(toggle, exact) if desk.workspace.search_enabled => {
                            if window.is_some() {
                                desk.defer_tag_search(
                                    &name,
                                    toggle,
                                    exact,
                                    target.stamp.clone(),
                                    w,
                                    cx,
                                );
                            } else {
                                desk.select_panel_tag(&name, toggle, exact, w, cx);
                            }
                        }
                        _ => {}
                    }
                });
            });
        }))
    }

    pub(super) fn build(
        &self,
        mut menu: PopupMenu,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let Some(owner) = self.desk.upgrade() else {
            return menu;
        };
        let desk = owner.read(cx);
        if !desk.tag_current(self.window, &self.stamp) {
            return menu;
        }
        let Some(row) = desk
            .tags
            .as_ref()
            .filter(|p| !p.loading)
            .and_then(|p| p.view(self.window))
            .filter(|p| self.index < p.limit)
            .and_then(|p| p.rows.get(self.index))
        else {
            return menu;
        };
        let marks = desk.tag_bookmarks();
        for entry in entries(desk, row, marks.as_deref()) {
            menu = match entry {
                Entry::Item(label, action) => self.item(menu, label, action),
                Entry::Separator => menu.separator(),
                Entry::Submenu(title, children) => {
                    let target = self.clone();
                    menu.submenu(title, w, cx, move |mut sub, _, _| {
                        for (label, action) in &children {
                            sub = target.item(sub, label, action.clone());
                        }
                        sub
                    })
                }
            };
        }
        menu
    }
}

enum Entry {
    Item(&'static str, Action),
    Separator,
    Submenu(&'static str, Vec<(&'static str, Action)>),
}

fn entries(desk: &Desk, row: &Row, marks: Option<&bookmarks::Rows>) -> Vec<Entry> {
    use Entry::*;
    let l = desk.appearance.language;
    let mut items = vec![
        Item(l.text("Переименовать…", "Rename…"), Action::Rename),
        Item(l.text("Переместить в…", "Move to…"), Action::Move),
        Separator,
    ];
    if desk.workspace.search_enabled {
        for (toggle, exact, label) in [
            (
                false,
                false,
                l.text("Найти с вложенными тегами", "Search including subtags"),
            ),
            (
                false,
                true,
                l.text("Найти только этот тег", "Search this tag only"),
            ),
            (
                true,
                false,
                l.text(
                    "Добавить или убрать ветку из поиска",
                    "Toggle branch in search",
                ),
            ),
            (
                true,
                true,
                l.text("Добавить или убрать только тег", "Toggle only this tag"),
            ),
        ] {
            items.push(Item(label, Action::Search(toggle, exact)));
        }
        items.push(Separator);
    }
    if let Some(snapshot) = marks {
        for exact in [false, true] {
            let exists = snapshot.tag_search(&row.key, exact).is_some();
            let title = match (exact, exists) {
                (false, false) => l.text("В закладки поиск по ветке…", "Bookmark branch search…"),
                (false, true) => l.text("Изменить закладку ветки…", "Edit branch bookmark…"),
                (true, false) => l.text("В закладки поиск по тегу…", "Bookmark exact tag search…"),
                (true, true) => l.text("Изменить закладку тега…", "Edit exact tag bookmark…"),
            };
            items.push(Item(
                title,
                Action::Bookmark(exact, snapshot.stamp().to_owned()),
            ));
        }
        items.push(Separator);
    }
    items.push(Item(
        l.text("Копировать тег с #", "Copy tag with #"),
        Action::Copy(CopyAs::Tag, false),
    ));
    items.push(Item(
        l.text("Копировать имя без #", "Copy name without #"),
        Action::Copy(CopyAs::Name, false),
    ));
    for (exact, title) in [
        (
            false,
            l.text("Копировать поиск по ветке", "Copy branch search"),
        ),
        (
            true,
            l.text("Копировать поиск по тегу", "Copy exact tag search"),
        ),
    ] {
        let children = [
            (CopyAs::Query, l.text("Запрос", "Query")),
            (CopyAs::Markdown, l.text("Блок Markdown", "Markdown block")),
            (CopyAs::Uri, l.text("Ссылка CheKakObs", "CheKakObs URI")),
            (CopyAs::Obsidian, l.text("Ссылка Obsidian", "Obsidian URI")),
        ]
        .into_iter()
        .map(|(format, label)| (label, Action::Copy(format, exact)))
        .collect();
        items.push(Submenu(title, children));
    }
    if row.branch {
        items.push(Separator);
        items.push(Item(
            l.text("Развернуть всю ветку", "Expand entire branch"),
            Action::Subtree(false),
        ));
        items.push(Item(
            l.text("Свернуть всю ветку", "Collapse entire branch"),
            Action::Subtree(true),
        ));
    }
    items
}

pub(super) fn describe(
    desk: &Desk,
    row: &Row,
    index: usize,
    marks: Option<&bookmarks::Rows>,
) -> Vec<serde_json::Value> {
    use serde_json::json;
    let item = |label: &'static str, action: Action| {
        let control = match action {
            Action::Rename => json!({"operation":"rename","index":index}),
            Action::Move => json!({"operation":"move","index":index}),
            Action::Search(toggle, exact) => json!({
                "operation":if toggle { "toggle" } else { "search" }, "index":index, "exact":exact
            }),
            Action::Bookmark(exact, _) => {
                json!({"operation":"bookmark","index":index,"exact":exact})
            }
            Action::Copy(format, exact) => {
                json!({"operation":"copy","index":index,"format":format.key(),"exact":exact})
            }
            Action::Subtree(fold) => {
                json!({"operation":if fold { "foldBranch" } else { "expandBranch" },"index":index})
            }
        };
        json!({"kind":"item","label":label,"control":control})
    };
    entries(desk, row, marks).into_iter().map(|entry| match entry {
        Entry::Item(label, action) => item(label, action),
        Entry::Separator => json!({"kind":"separator"}),
        Entry::Submenu(label, children) => json!({
            "kind":"submenu","label":label,
            "items":children.into_iter().map(|(name, action)| item(name, action)).collect::<Vec<_>>()
        }),
    }).collect()
}
