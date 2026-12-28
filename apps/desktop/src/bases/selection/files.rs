use super::*;
use crate::tree_menu::TreeCopy;
use gpui_component::menu::PopupMenu;
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Copy(TreeCopy),
    Show,
    Bookmark,
}

impl Action {
    pub(super) fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "copyPaths" => Self::Copy(TreeCopy::Path),
            "copyAbsolutePaths" => Self::Copy(TreeCopy::Absolute),
            "copyUris" => Self::Copy(TreeCopy::Uri(false)),
            "copyObsidianUris" => Self::Copy(TreeCopy::Uri(true)),
            "copyWikiLinks" => Self::Copy(TreeCopy::Link(false)),
            "copyMarkdownLinks" => Self::Copy(TreeCopy::Link(true)),
            "showFiles" => Self::Show,
            "bookmarkFiles" => Self::Bookmark,
            _ => return None,
        })
    }
}

impl Desk {
    pub(super) fn range_context_menu(
        &self,
        field: Stateful<Div>,
        view: &View,
        at: Location,
        cx: &Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let act = std::rc::Rc::new(self.range_handler(view, at));
        let lang = self.appearance.language;
        let properties = self.workspace.properties;
        let files = self.workspace.files_enabled;
        let bookmarks = self.workspace.bookmarks_enabled;
        let generation = Arc::downgrade(&view.generation);
        let geometry = view
            .selection
            .as_ref()
            .map(|s| std::rc::Rc::downgrade(&s.geometry));
        field
            .context_menu(move |mut menu: PopupMenu, _, _| {
                let item = |menu: PopupMenu, label: &'static str, change: Change| {
                    let owner = owner.clone();
                    let act = act.clone();
                    let generation = generation.clone();
                    let geometry = geometry.clone();
                    menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |desk, cx| {
                            if !desk.workspace.bases
                                || !desk.panel_mut(at, &generation).is_some_and(|v| {
                                    v.mcp_idle()
                                        && !v.checking
                                        && v.selection.as_ref().is_some_and(|s| {
                                            geometry.as_ref().is_some_and(|g| {
                                                g.ptr_eq(&std::rc::Rc::downgrade(&s.geometry))
                                            })
                                        })
                                })
                            {
                                return;
                            }
                            act(desk, change, w, cx);
                        });
                    }))
                };
                menu = item(
                    menu,
                    lang.text("Копировать ячейки", "Copy cells"),
                    Change::Copy,
                );
                if properties {
                    menu = item(
                        menu,
                        lang.text("Вставить…", "Paste…"),
                        Change::Paste(RangeMode::Values),
                    );
                    menu = item(
                        menu,
                        lang.text("Удалить свойства…", "Delete properties…"),
                        Change::Paste(RangeMode::DeleteProperties),
                    );
                }
                menu = menu.separator();
                menu = item(
                    menu,
                    lang.text("Копировать пути файлов", "Copy file paths"),
                    Change::Files(Action::Copy(TreeCopy::Path)),
                );
                for (title, format) in [
                    (lang.text("Копировать полные пути", "Copy absolute paths"), TreeCopy::Absolute),
                    (lang.text("Копировать URI CheKakObs", "Copy CheKakObs URIs"), TreeCopy::Uri(false)),
                    (lang.text("Копировать URI Obsidian", "Copy Obsidian URIs"), TreeCopy::Uri(true)),
                ] {
                    menu = item(menu, title, Change::Files(Action::Copy(format)));
                }
                menu = item(
                    menu,
                    lang.text("Копировать вики-ссылки", "Copy wiki links"),
                    Change::Files(Action::Copy(TreeCopy::Link(false))),
                );
                menu = item(
                    menu,
                    lang.text("Копировать Markdown-ссылки", "Copy Markdown links"),
                    Change::Files(Action::Copy(TreeCopy::Link(true))),
                );
                if files {
                    menu = item(
                        menu,
                        lang.text("Выделить в проводнике", "Select in file explorer"),
                        Change::Files(Action::Show),
                    );
                }
                if bookmarks {
                    menu = item(
                        menu,
                        lang.text("Добавить в закладки…", "Bookmark files…"),
                        Change::Files(Action::Bookmark),
                    );
                }
                item(
                    menu.separator(),
                    lang.text("Снять выделение", "Clear selection"),
                    Change::Clear,
                )
            })
            .into_any_element()
    }

    pub(super) fn range_files(
        &mut self,
        at: Location,
        id: &std::sync::Weak<()>,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if !self.workspace.bases
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
        {
            return Err("Завершите текущую операцию");
        }
        let vault = self.v.clone();
        let v = self
            .panel_mut(at, id)
            .filter(|v| {
                id.ptr_eq(&Arc::downgrade(&v.generation))
                    && v.mcp_idle()
                    && !v.checking
                    && !v.source
            })
            .ok_or("Обновите таблицу")?;
        let doc = v
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("База недоступна")?;
        if doc
            .file_revision()
            .is_some_and(|r| vault.base_changed(&v.path, r))
        {
            return Err("Обновите базу");
        }
        let table = doc.table.as_ref().map_err(|_| "Таблица недоступна")?;
        let selection = v.selection.as_ref().ok_or("Выделите ячейки")?;
        let ranks = selection.visible.ranks(selection.rows());
        let mut paths = Vec::new();
        let mut seen = BTreeSet::new();
        let expanded = BTreeSet::new();
        for rank in ranks {
            let row = selection
                .visible
                .get(rank)
                .and_then(|i| table.rows.get(i))
                .ok_or("Обновите выделение")?;
            if !vault.visible_file(&row.path, &expanded) {
                return Err("Обновите список файлов");
            }
            if seen.insert(row.path.as_str()) {
                paths.push(row.path.clone());
            }
        }
        let count = paths.len();
        if count == 0 {
            return Err("Нет выделенных файлов");
        }
        if let Action::Copy(format) = action {
            let files = paths.iter().map(String::as_str).collect::<Vec<_>>();
            if !self.copy_tree_entries(&files, format, cx) {
                return Ok(json!({"dispatched":false,"copied":false,"error":self.status}));
            }
            return Ok(json!({"dispatched":true,"copied":true,"count":count}));
        }
        let geometry = std::rc::Rc::downgrade(&selection.geometry);
        let queued = if let Some(host) = &self.file_host {
            host.with_owner(
                move |desk, w, cx| {
                    if geometry.upgrade().is_some() {
                        desk.finish_range_files(action, paths, w, cx);
                    }
                },
                cx,
            );
            true
        } else if let Some((Host::Window(editor), _)) = at {
            let blocks = self
                .window_blocks
                .get(&editor)
                .filter(|b| b.active && b.window == w.window_handle())
                .ok_or("Обновите окно заметки")?;
            let owner = blocks.owner;
            let source = blocks.window;
            let desk = cx.weak_entity();
            let id = id.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |_, main, cx| {
                    let _ = desk.update(cx, |d, cx| {
                        if d.window_blocks
                            .get(&editor)
                            .is_some_and(|b| b.active && b.window == source && b.owner == owner)
                            && d.panel_mut(at, &id).is_some_and(|v| {
                                v.mcp_idle()
                                    && v.selection.as_ref().is_some_and(|s| {
                                        geometry.ptr_eq(&std::rc::Rc::downgrade(&s.geometry))
                                    })
                            })
                        {
                            d.finish_range_files(action, paths, main, cx);
                        }
                    });
                });
            });
            true
        } else {
            self.apply_range_files(action, paths, w, cx)?;
            false
        };
        Ok(json!({"dispatched":true,"queued":queued,"count":count}))
    }

    fn finish_range_files(
        &mut self,
        action: Action,
        paths: Vec<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.apply_range_files(action, paths, w, cx) {
            Ok(()) => w.activate_window(),
            Err(message) => {
                self.status = message.into();
                cx.notify();
            }
        }
    }

    fn apply_range_files(
        &mut self,
        action: Action,
        paths: Vec<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.jump_busy(cx)
            || self.mcp_dialog_open()
            || self.mark_edit.is_some()
            || self.deleting.is_some()
            || self.rename.is_some()
            || self.picker.is_some()
            || !self.workspace.bases
        {
            return Err("Завершите операцию в главном окне");
        }
        let first = paths.first().ok_or("Нет выделенных файлов")?.clone();
        let mut expanded = self.collapsed.clone();
        for path in &paths {
            self.v
                .expand_tree_path(path, &mut expanded)
                .map_err(|_| "Обновите список файлов")?;
        }
        match action {
            Action::Bookmark if self.workspace.bookmarks_enabled => {
                self.place_marks(
                    paths.into_iter().map(vault::MarkItem::File).collect(),
                    w,
                    cx,
                );
            }
            Action::Show if self.workspace.files_enabled => {
                self.collapsed = expanded;
                self.reveal_tree_path(first.clone(), w, cx);
                self.selection.files = paths.into_iter().collect();
                self.selection.anchor = Some(first);
                self.tree_focus.focus(w, cx);
            }
            _ => return Err("Включите проводник или закладки"),
        }
        cx.notify();
        Ok(())
    }
}
