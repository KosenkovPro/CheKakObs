use super::*;
use gpui_component::menu::PopupMenu;
use mark_edit::Action;
pub(crate) mod clipboard;
mod navigation;
pub(crate) mod open;
pub(crate) mod reveal;
pub(crate) use self::navigation::{Cursor, Step};
use vault::{Bookmark, MarkChange, MarkItem};

pub(super) fn menu_item(menu: PopupMenu, desk: &WeakEntity<Desk>, cmd: Cmd, cx: &App) -> PopupMenu {
    let Some(owner) = desk.upgrade() else {
        return menu;
    };
    let s = owner.read(cx);
    if !s.workspace.bookmarks_enabled {
        return menu;
    }
    let active = match &cmd {
        Cmd::MarkFile(path) => s.workspace.bookmarks.contains(path),
        Cmd::ToggleMark(mark) => s.workspace.targets.contains(mark),
        _ => return menu,
    };
    let multiple = matches!(&cmd,Cmd::MarkFile(path) if s.selection.files.contains(path) && s.selection.files.len()>1);
    let label = if multiple {
        format!(
            "{} · {}",
            s.appearance
                .language
                .text("Добавить в закладки", "Bookmark selection"),
            s.selection.files.len()
        )
    } else if active {
        s.appearance
            .language
            .text("Изменить закладку…", "Edit bookmark…")
            .to_string()
    } else {
        s.appearance
            .language
            .text("Добавить в закладки…", "Bookmark…")
            .to_string()
    };
    let cmd = if multiple { Cmd::MarkSelection } else { cmd };
    let desk = desk.clone();
    menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
        let _ = desk.update(cx, |s, cx| s.action(cmd.clone(), w, cx));
    }))
}

impl Desk {
    pub(super) fn can_mark_tab(&self) -> bool {
        if self.empty_index().is_some() || !self.workspace.bookmarks_enabled {
            return false;
        }
        if let Some(g) = &self.graph {
            return g.options.local.is_none();
        }
        if let Some(i) = self.web.active {
            return self.web.items.get(i).is_some_and(|p| p.loaded);
        }
        self.special_view() || !self.tabs.is_empty()
    }
    pub(super) fn mark_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.empty_index().is_some() {
            return;
        }
        if let Some(g) = &self.graph {
            match vault::GraphBookmark::try_from(g.state(true, cx)) {
                Ok(graph) => {
                    self.place_marks(vec![MarkItem::Target(Bookmark::Graph(graph))], w, cx)
                }
                Err(e) => self.status = e,
            }
        } else if let Some(i) = self.web.active {
            let p = &self.web.items[i];
            if !p.loaded {
                self.status = self
                    .appearance
                    .language
                    .text("Дождитесь загрузки страницы", "Wait for the page to load")
                    .into();
                return;
            }
            match vault::web::address(&p.url) {
                Ok(url) => self.place_marks(vec![MarkItem::Target(Bookmark::Link(url))], w, cx),
                Err(e) => self.status = e,
            }
        } else if let Some(path) = self
            .pdf
            .active
            .as_ref()
            .map(|p| &p.path)
            .or_else(|| self.board.as_ref().map(|b| &b.path))
            .or_else(|| self.base.as_ref().map(|b| &b.path))
            .or_else(|| self.tabs.get(self.active).map(|t| &t.n.path))
        {
            self.place_marks(vec![MarkItem::File(path.clone())], w, cx)
        }
    }
    pub(super) fn mark_tabs(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut items = Vec::new();
        items.extend(
            self.group_tabs()
                .into_iter()
                .filter(|t| t.popout.is_none())
                .map(|t| MarkItem::File(t.n.path.clone())),
        );
        items.extend(self.boards.iter().map(|b| MarkItem::File(b.path.clone())));
        items.extend(self.bases.iter().map(|b| MarkItem::File(b.path.clone())));
        items.extend(self.pdf.tabs.iter().map(|b| MarkItem::File(b.path.clone())));
        for p in self.web.items.iter().filter(|p| p.loaded) {
            if let Ok(url) = vault::web::address(&p.url) {
                items.push(MarkItem::Target(Bookmark::Link(url)));
            }
        }
        if let Some(g) = self.graph.as_ref().or(self.graph_tab.as_ref())
            && let Ok(graph) = vault::GraphBookmark::try_from(g.state(true, cx))
        {
            items.push(MarkItem::Target(Bookmark::Graph(graph)));
        }
        self.place_marks(items, w, cx);
    }
    pub(super) fn mark_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let term = self.q.read(cx).value().to_string();
        if term.trim().is_empty() {
            self.status = self
                .appearance
                .language
                .text("Введите запрос", "Enter a search query")
                .into();
            return;
        }
        self.place_marks(
            vec![MarkItem::Target(Bookmark::Search {
                term,
                case_sensitive: self.case_sensitive,
            })],
            w,
            cx,
        );
    }
    pub(super) fn mark_at_cursor(&mut self, block: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self
            .tabs
            .get(self.active)
            .filter(|_| !self.preview() && self.graph.is_none())
        else {
            self.status = self
                .appearance
                .language
                .text(
                    "Установите курсор в редакторе заметки",
                    "Place the cursor in the note editor",
                )
                .into();
            return;
        };
        let e = t.e.read(cx);
        let row = e.cursor_position().line as usize;
        let text = e.value();
        match if block {
            Bookmark::block(&t.n.path, &text, row)
        } else {
            Bookmark::heading(&t.n.path, &text, row)
        } {
            Ok(mark) => self.place_marks(vec![MarkItem::Target(mark)], w, cx),
            Err(e) => self.status = e,
        }
    }
    pub(super) fn visit_mark(&mut self, target: Bookmark, w: &mut Window, cx: &mut Context<Self>) {
        if !self.guard_file_edit(cx) {
            return;
        }
        match &target {
            Bookmark::Link(url) => self.open_web(url, w, cx),
            Bookmark::Graph(g) => {
                if !self.workspace.graph {
                    self.status = self
                        .appearance
                        .language
                        .text("Граф выключен", "Graph is disabled")
                        .into();
                    return;
                }
                if !self.sync(w, cx) {
                    return;
                }
                let existing = self
                    .graph_tabs()
                    .find(|graph| {
                        vault::GraphBookmark::try_from(graph.state(true, cx))
                            .ok()
                            .as_ref()
                            == Some(g)
                    })
                    .map(|graph| (graph.query.entity_id(), self.graph_owner(graph)));
                if let Some((id, owner)) = existing {
                    if !self.graph_active(id) {
                        self.place_graph(id, &owner, w, cx);
                    }
                } else {
                    self.open_graph_tab(g.state().clone(), w, cx);
                }
            }
            Bookmark::Heading { path, .. } | Bookmark::Block { path, .. } => {
                let local = self.at_note(path);
                if !local {
                    self.navigate(path.clone(), w, cx);
                }
                let Some(t) = self.tabs.get(self.active).filter(|t| t.n.path == *path) else {
                    return;
                };
                match target.row(&t.e.read(cx).value()) {
                    Ok(row) => {
                        if local {
                            self.remember_jump(row, false, cx);
                        }
                        self.jump_in_mode(row, w, cx)
                    }
                    Err(e) => self.status = e,
                }
            }
            Bookmark::Folder(folder) => self.reveal_tree_path(folder.clone(), w, cx),
            Bookmark::Search {
                term,
                case_sensitive,
            } => {
                self.open_saved_search(term, *case_sensitive, w, cx);
            }
        }
    }
    pub(super) fn fold_marks(&mut self, source: &Rows, fold: bool, cx: &mut Context<Self>) {
        if source.current(self) && self.mark_edit.is_none() {
            self.organize_marks(MarkChange::FoldAll(fold), cx);
        }
    }

    pub(super) fn fold_marks_button(&self, source: &Rows) -> Option<(Stateful<Div>, bool)> {
        let lang = self.appearance.language;
        let first = source.order.iter().find(|r| r.item.group())?;
        let fold = !first.folded || source.order.iter().any(|r| r.item.group() && !r.folded);
        let (icon, label) = if fold {
            (
                Icon::FoldFolders,
                lang.text(
                    "Свернуть все группы закладок",
                    "Collapse all bookmark groups",
                ),
            )
        } else {
            (
                Icon::UnfoldFolders,
                lang.text(
                    "Развернуть все группы закладок",
                    "Expand all bookmark groups",
                ),
            )
        };
        let hover = self.chrome_hover();
        Some((
            div()
                .id("fold-all-bookmarks")
                .role(Role::Button)
                .aria_label(label)
                .cursor_pointer()
                .rounded_md()
                .p_1()
                .hover(move |d| d.bg(hover))
                .child(self.glyph(icon, 16.))
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx)),
            fold,
        ))
    }

    pub(super) fn marks_panel(&self, width: Pixels, cx: &Context<Self>) -> Stateful<Div> {
        let lang = self.appearance.language;
        let snapshot = self.visible_marks();
        let list = div()
            .id("bookmarks")
            .track_focus(&self.mark_cursor.focus)
            .tab_index(0)
            .w(width)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(self.panel())
            .p_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(self.btn(
                        80040,
                        lang.text("← Файлы и поиск", "← Files and search").into(),
                        Cmd::Bookmarks,
                        cx,
                    )))
                    .when_some(self.fold_marks_button(&snapshot), |d, (button, fold)| {
                        let source = snapshot.clone();
                        d.child(button.on_click(
                            cx.listener(move |s, _, _, cx| s.fold_marks(&source, fold, cx)),
                        ))
                    })
                    .child(self.tool(80042, Icon::FolderPlus, Cmd::NewMarkGroup, cx))
                    .when(self.can_mark_tab(), |d| {
                        d.child(self.tool(80041, Icon::Bookmark, Cmd::Bookmark, cx))
                    }),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_color(self.accent())
                    .child(lang.text("Закладки", "Bookmarks")),
            );
        let list = list.children(self.transfer_bar(cx.weak_entity()));
        let body = if snapshot.rows.is_empty() {
            list.child(div().flex_1().p_2().text_sm().child(lang.text(
                "Пока нет закладок. Откройте меню файла, папки, заголовка или поиска.",
                "No bookmarks yet. Open the menu of a file, folder, heading or search to add one.",
            )))
        } else {
            list.child(
                uniform_list(
                    "mark-items",
                    snapshot.rows.len(),
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|index| {
                                let (i, row) = snapshot.rows.get(index)?;
                                Some(s.mark_row(*i, row.clone(), &snapshot, cx))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.mark_scroll)
                .flex_1()
                .min_h_0()
                .w_full(),
            )
        };
        let accent = self.accent();
        body.child(
            div()
                .id("end-marks")
                .min_h(px(36.))
                .px_2()
                .py_2()
                .text_xs()
                .when(!self.workspace.mark_order.is_empty(), |d| {
                    d.opacity(0.65).child(lang.text(
                        "Перетащите сюда для возврата в корень",
                        "Drop here to move to the root",
                    ))
                })
                .drag_over::<mark_edit::Drag>(move |d, _, _, _| d.border_t_2().border_color(accent))
                .on_drop(cx.listener(|s, drag: &mark_edit::Drag, _, cx| {
                    if !s.valid_mark_drag(drag) {
                        return;
                    }
                    s.organize_marks(
                        MarkChange::Move {
                            source: drag.item.clone(),
                            before: None,
                            inside: false,
                        },
                        cx,
                    )
                })),
        )
    }

    fn mark_row(
        &self,
        i: usize,
        row: vault::MarkRow,
        snapshot: &std::rc::Rc<Rows>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let label = clipboard::label(&row, lang);
        let key = row.item;
        let group = key.group();
        let (default_label, open) = match &key {
            MarkItem::File(p) => (p.clone(), Cmd::Open(p.clone())),
            MarkItem::Group(_) => (row.title, Cmd::ManageMark(Action::Fold(key.clone()))),
            MarkItem::Target(m) => (target_label(m, lang), Cmd::VisitMark(m.clone())),
        };
        let remove = Cmd::ManageMark(Action::Remove(key.clone()));
        let desk = cx.weak_entity();
        let removal = snapshot.clone();
        let drag = mark_edit::Drag {
            snapshot: std::rc::Rc::downgrade(snapshot),
            item: key.clone(),
            label: label.clone(),
        };
        let accent = self.accent();
        let hover = self.selected();
        let preview = match &open {
            Cmd::Open(path) if self.workspace.page_preview && self.previewable_file(path) => {
                Some(vault::PreviewTarget::File(path.clone(), None))
            }
            _ => None,
        };
        let transfer = drag.clone();
        let button = div().id(("bookmark", i));
        #[cfg(all(test, windows))]
        let button = button.when(
            group || matches!(&open,Cmd::Open(path) if path=="План.md"),
            |d| {
                d.relative().child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, _, _| {
                            let handle = if group {
                                &crate::smoke::MARK_GROUP
                            } else {
                                &crate::smoke::MARK_FILE
                            };
                            handle.with(|p| p.set(Some(bounds.center())));
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            },
        );
        #[cfg(all(test, windows))]
        let button = button.when(
            matches!(open, Cmd::VisitMark(Bookmark::Heading { .. })),
            |d| {
                d.relative().child(
                    canvas(
                        |_, _, _| (),
                        |bounds, _, _, _| {
                            crate::smoke::MARK_POINT.with(|p| p.set(Some(bounds.center())));
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            },
        );
        let style = crate::tree_style::Style::new(self);
        let cursor = self.mark_cursor.selected.as_ref() == Some(&key);
        let select = key.clone();
        let source = snapshot.clone();
        style
            .row_frame(
                div().id(("bookmark-row", i)).group("bookmark-row"),
                row.depth,
                group,
                matches!(&key, MarkItem::File(path) if self.active_tree_path() == Some(path.as_str())),
                false,
                cursor,
            )
            .child(
                button
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .flex()
                    .items_center()
                    .h_full()
                    .child(style.bookmark_icon(&key, row.folded))
                    .when_some(preview, |d, t| {
                        d.on_mouse_move(
                            cx.listener(move |s, e, _, cx| s.hover_target(t.clone(), e, cx)),
                        )
                    })
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(default_label.clone()).build(w, cx)
                    })
                    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                    .drag_over::<mark_edit::Drag>(move |d, _, w, _| {
                        if group && !w.modifiers().shift {
                            d.bg(hover).border_1().border_color(accent)
                        } else {
                            d.border_t_2().border_color(accent)
                        }
                    })
                    .on_drop(cx.listener(move |s, drag: &mark_edit::Drag, w, cx| {
                        if drag.item != key && s.valid_mark_drag(drag) {
                            s.organize_marks(
                                MarkChange::Move {
                                    source: drag.item.clone(),
                                    before: Some(key.clone()),
                                    inside: group && !w.modifiers().shift,
                                },
                                cx,
                            );
                        }
                    }))
                    .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                        if !source.current(s) || s.mark_edit.is_some() {
                            return;
                        }
                        s.mark_cursor.selected = Some(select.clone());
                        if group {
                            s.mark_cursor.focus.focus(w, cx);
                        }
                        s.open_mark_item(select.clone(), crate::search_panel::SearchOpen::from_modifiers(event.modifiers()), w, cx);
                    }))
                    .context_menu(move |menu, _, cx| row_menu(menu, &desk, &transfer, None, cx)),
            )
            .child(
                div()
                    .id(("unmark", i))
                    .when(!cursor, |d| d.invisible().group_hover("bookmark-row", |d| d.visible()))
                    .flex_none()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(move |d| d.text_color(rgb(0xef6374)))
                    .child(self.glyph(Icon::Close, 13.))
                    .role(Role::Button)
                    .aria_label(
                        self.appearance
                            .language
                            .text("Удалить закладку", "Remove bookmark"),
                    )
                    .tooltip({
                        let text = self
                            .appearance
                            .language
                            .text("Удалить закладку", "Remove bookmark");
                        move |w, cx| gpui_component::tooltip::Tooltip::new(text).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if removal.current(s) && !s.mcp_dialog_open() && !s.jump_busy(cx) {
                            s.action(remove.clone(), w, cx);
                        }
                    })),
            )
    }
}

pub(super) fn target_label(m: &Bookmark, lang: vault::UiLanguage) -> String {
    m.display_label(lang)
}

#[derive(Default)]
pub(super) struct Cache(std::cell::RefCell<Option<std::rc::Rc<Rows>>>);

type TagSearches = std::collections::BTreeMap<String, [Option<String>; 2]>;

pub(super) struct Rows {
    stamp: std::cell::OnceCell<String>,
    tag_searches: std::cell::OnceCell<TagSearches>,
    epoch: std::sync::Weak<()>,
    files: std::collections::BTreeSet<String>,
    targets: std::collections::BTreeSet<Bookmark>,
    order: Vec<vault::MarkRow>,
    pub rows: Vec<(usize, vault::MarkRow)>,
}
impl Rows {
    // Include searches in folded groups. Keep explicitly case-sensitive
    // searches separate from catalog rows, which merge tag spellings.
    fn tag_searches(&self) -> &TagSearches {
        self.tag_searches.get_or_init(|| {
            let mut searches = TagSearches::new();
            for target in &self.targets {
                if let Bookmark::Search {
                    term,
                    case_sensitive: false,
                } = target
                    && let Some((key, exact)) = crate::tags::tag_term(term.trim())
                {
                    searches.entry(key).or_default()[usize::from(exact)]
                        .get_or_insert_with(|| term.clone());
                }
            }
            searches
        })
    }

    pub(super) fn tag_search(&self, key: &str, exact: bool) -> Option<&str> {
        self.tag_searches().get(key)?[usize::from(exact)].as_deref()
    }

    pub(super) fn stamp(&self) -> &str {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.stamp.get_or_init(|| {
            crate::mcp_session::digest_hex(&format!(
                "{:?}:{:?}",
                std::time::SystemTime::now(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ))
        })
    }
    pub(super) fn visible(&self, index: usize) -> bool {
        self.rows.binary_search_by_key(&index, |(i, _)| *i).is_ok()
    }

    pub fn current(&self, d: &Desk) -> bool {
        self.epoch.ptr_eq(&Arc::downgrade(&d.window_epoch))
            && self.files == d.workspace.bookmarks
            && self.targets == d.workspace.targets
            && self.order == d.workspace.mark_order
    }
}
impl Desk {
    pub(super) fn visible_marks(&self) -> std::rc::Rc<Rows> {
        let mut cache = self.mark_cache.0.borrow_mut();
        if let Some(rows) = cache.as_ref().filter(|rows| rows.current(self)) {
            return rows.clone();
        }
        let mut hidden = None;
        let rows = self
            .workspace
            .mark_rows()
            .into_iter()
            .enumerate()
            .filter(|(_, row)| {
                if hidden.is_some_and(|depth| row.depth > depth) {
                    return false;
                }
                hidden = row.folded.then_some(row.depth);
                true
            })
            .collect();
        let data = std::rc::Rc::new(Rows {
            stamp: Default::default(),
            tag_searches: Default::default(),
            epoch: Arc::downgrade(&self.window_epoch),
            files: self.workspace.bookmarks.clone(),
            targets: self.workspace.targets.clone(),
            order: self.workspace.mark_order.clone(),
            rows,
        });
        *cache = Some(data.clone());
        data
    }

    pub(super) fn valid_mark_drag(&self, drag: &mark_edit::Drag) -> bool {
        self.workspace.bookmarks_enabled
            && self.mark_edit.is_none()
            && self.move_progress.is_none()
            && drag
                .snapshot
                .upgrade()
                .is_some_and(|rows| rows.current(self))
    }
}

// The pending move belongs to this vault, not to the OS clipboard. Closing
// either panel is harmless. No data changes until a destination is chosen.
type Transfer = std::rc::Rc<mark_edit::Drag>;

impl Desk {
    fn finish_mark_transfer(
        &mut self,
        source: &Transfer,
        before: Option<MarkItem>,
        inside: bool,
        cx: &mut Context<Self>,
    ) {
        if !self
            .mark_transfer
            .as_ref()
            .is_some_and(|active| std::rc::Rc::ptr_eq(active, source))
            || !self.valid_mark_drag(source)
        {
            return;
        }
        self.organize_marks(
            MarkChange::Move {
                source: source.item.clone(),
                before,
                inside,
            },
            cx,
        );
    }

    pub(super) fn transfer_bar(&self, desk: WeakEntity<Desk>) -> Option<Div> {
        let moving = self
            .mark_transfer
            .as_ref()
            .filter(|drag| self.valid_mark_drag(drag))?
            .clone();
        let other = desk.clone();
        let cancel = moving.clone();
        let hover = self.selected();
        Some(
            div()
                .flex()
                .flex_col()
                .p_1()
                .gap_1()
                .text_xs()
                .child(div().truncate().child(self.appearance.language.text(
                    "Ctrl+V · сюда   Ctrl+Shift+V · перед   Esc · отмена",
                    "Ctrl+V · here   Ctrl+Shift+V · before   Esc · cancel",
                )))
                .child(div().truncate().child(format!(
                    "{} · {}",
                    self.appearance.language.text("Перенос", "Moving"),
                    moving.label
                )))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .id("mark-to-root")
                                .cursor_pointer()
                                .rounded_sm()
                                .px_1()
                                .hover(move |b| b.bg(hover))
                                .child(self.appearance.language.text("В корень", "Move to root"))
                                .on_click(move |_, _, cx| {
                                    let _ = desk.update(cx, |d, cx| {
                                        d.finish_mark_transfer(&moving, None, false, cx)
                                    });
                                }),
                        )
                        .child(
                            div()
                                .id("cancel-mark-transfer")
                                .cursor_pointer()
                                .rounded_sm()
                                .px_1()
                                .hover(move |b| b.bg(hover))
                                .child(self.appearance.language.text("Отмена", "Cancel"))
                                .on_click(move |_, _, cx| {
                                    let _ = other.update(cx, |d, cx| {
                                        if d.mark_transfer.as_ref().is_some_and(|active| {
                                            std::rc::Rc::ptr_eq(active, &cancel)
                                        }) {
                                            d.mark_transfer = None;
                                            cx.notify();
                                        }
                                    });
                                }),
                        ),
                ),
        )
    }
}

pub(super) fn row_menu(
    menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    row: &mark_edit::Drag,
    window: Option<AnyWindowHandle>,
    cx: &App,
) -> PopupMenu {
    let Some(owner) = desk.upgrade() else {
        return menu;
    };
    let d = owner.read(cx);
    if !d.valid_mark_drag(row) {
        return menu;
    }
    let lang = d.appearance.language;
    let group = row.item.group();
    let panes = open::extra_panes(d, &row.item);
    let menu = if !panes.is_empty() {
        open::menu(menu, desk, row, window, lang, panes)
    } else {
        menu
    };
    let menu = if reveal::available(d, &row.item).is_some() {
        reveal::menu(menu, desk, row, window, lang)
    } else {
        menu
    };
    let menu = clipboard::menu(menu, desk, row, window, lang);
    let mut menu = transfer_menu(menu, desk, row, cx);
    let mut actions = Vec::new();
    if let MarkItem::Group(parent) = row.item {
        actions.push((
            lang.text("Новая подгруппа…", "New subgroup…"),
            Action::Choose(Some(parent)),
        ));
    }
    actions.push((
        if group {
            lang.text("Изменить название", "Rename group")
        } else {
            lang.text("Изменить закладку…", "Edit bookmark…")
        },
        Action::Rename(row.item.clone()),
    ));
    actions.push((
        if group {
            lang.text("Удалить группу…", "Remove group…")
        } else {
            lang.text("Удалить закладку", "Remove bookmark")
        },
        Action::Remove(row.item.clone()),
    ));
    for (label, action) in actions {
        let desk = desk.clone();
        let source = row.clone();
        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
            let _ = desk.update(cx, |d, cx| {
                if !d.valid_mark_drag(&source)
                    || d.jump_busy(cx)
                    || d.mcp_dialog_open()
                    || window.is_some_and(|h| h != w.window_handle() || !d.has_window(h))
                {
                    return;
                }
                if matches!(action, Action::Choose(_)) {
                    d.edit_mark(None, false, w, cx);
                }
                d.change_mark(action.clone(), w, cx);
                cx.notify();
            });
        }));
    }
    menu
}

fn transfer_menu(
    mut menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    row: &mark_edit::Drag,
    cx: &App,
) -> PopupMenu {
    let Some(owner) = desk.upgrade() else {
        return menu;
    };
    let d = owner.read(cx);
    if !d.valid_mark_drag(row) {
        return menu;
    }
    if let Some(source) = d.mark_transfer.as_ref().filter(|x| d.valid_mark_drag(x))
        && source.item != row.item
    {
        for (inside, label) in [
            (
                true,
                d.appearance
                    .language
                    .text("Переместить в эту группу", "Move into this group"),
            ),
            (
                false,
                d.appearance
                    .language
                    .text("Переместить перед этим пунктом", "Move before this item"),
            ),
        ] {
            if inside && !row.item.group() {
                continue;
            }
            let desk = desk.clone();
            let source = source.clone();
            let dest = row.item.clone();
            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                let _ = desk.update(cx, |d, cx| {
                    d.finish_mark_transfer(&source, Some(dest.clone()), inside, cx)
                });
            }));
        }
    }
    let drag = row.clone();
    let desk = desk.clone();
    menu.item(
        PopupMenuItem::new(if row.item.group() {
            d.appearance
                .language
                .text("Переместить группу…  Ctrl+X", "Move group…  Ctrl+X")
        } else {
            d.appearance
                .language
                .text("Переместить закладку…  Ctrl+X", "Move bookmark…  Ctrl+X")
        })
        .on_click(move |_, _, cx| {
            let _ = desk.update(cx, |d, cx| {
                if d.valid_mark_drag(&drag) {
                    d.mark_transfer = Some(std::rc::Rc::new(drag.clone()));
                    cx.notify();
                }
            });
        }),
    )
}
