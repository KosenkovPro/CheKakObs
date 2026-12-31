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

type Geometry = std::rc::Weak<std::cell::RefCell<drag::Geometry>>;

pub(crate) struct FileRequest {
    at: Location,
    source: AnyWindowHandle,
    detached: Option<(String, EntityId)>,
    generation: std::sync::Weak<()>,
    geometry: Geometry,
    cells: [Cell; 3],
    paths: Vec<String>,
    action: Action,
}

impl FileRequest {
    pub(crate) fn finish(
        self,
        d: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> chekakobs_mcp::Reply {
        let stale = "Обновите выделение в окне базы";
        let (paths, geometry, cells) = if let Some((path, id)) = &self.detached {
            let child = d
                .files_out
                .get(path)
                .filter(|link| link.window == self.source && link.view.entity_id() == *id)
                .ok_or(stale)?
                .view
                .clone();
            child.update(cx, |desk, cx| {
                desk.range_paths(self.at, &self.generation, cx)
            })?
        } else {
            let Some((Host::Window(editor), _)) = self.at else {
                return Err(stale);
            };
            if !d.window_blocks.get(&editor).is_some_and(|b| {
                b.active && b.window == self.source && b.owner == w.window_handle()
            }) {
                return Err(stale);
            }
            d.range_paths(self.at, &self.generation, cx)?
        };
        if !geometry.ptr_eq(&self.geometry) || cells != self.cells || paths != self.paths {
            return Err(stale);
        }
        let reply = d.apply_range_files(self.action, paths, w, cx)?;
        if reply["dispatched"] == true {
            w.activate_window();
        }
        Ok(reply)
    }

    fn apply_menu_choice(self, d: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
        if let Err(message) = self.finish(d, w, cx) {
            d.status = message.into();
            cx.notify();
        }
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
        let formatted = view.csv_formatted();
        let separator = view.csv_separator;
        let lang = self.appearance.language;
        let properties = self.workspace.properties;
        let multi = view.selection.as_ref().is_some_and(|s| s.anchor != s.head);
        let across = view
            .selection
            .as_ref()
            .is_some_and(|s| s.columns().count() >= 2);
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
                                        && (!matches!(change, Change::ExportCsv)
                                            || (formatted == v.csv_formatted()
                                                && separator == v.csv_separator))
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
                    lang.text(
                        "Показать или скрыть статистику",
                        "Toggle selection statistics",
                    ),
                    Change::Statistics,
                );
                menu = item(
                    menu,
                    lang.text("Копировать ячейки", "Copy cells"),
                    Change::Copy(RangeCopy::Cells),
                );
                menu = item(
                    menu,
                    lang.text("Копировать с заголовками (TSV)", "Copy with headers (TSV)"),
                    Change::Copy(RangeCopy::WithHeaders),
                );
                menu = item(
                    menu,
                    lang.text("Копировать как таблицу Markdown", "Copy as Markdown table"),
                    Change::Copy(RangeCopy::Markdown),
                );
                menu = item(
                    menu,
                    if formatted {
                        lang.text(
                            "Выделение в CSV с форматами…",
                            "Export formatted selection to CSV…",
                        )
                    } else {
                        lang.text(
                            "Экспортировать выделение в CSV…",
                            "Export selection to CSV…",
                        )
                    },
                    Change::ExportCsv,
                );
                if properties {
                    menu = item(
                        menu,
                        lang.text("Вставить…", "Paste…"),
                        Change::Paste(RangeMode::Values),
                    );
                    menu = item(
                        menu,
                        lang.text("Копировать с типами", "Copy with types"),
                        Change::CopyTyped,
                    );
                    menu = item(
                        menu,
                        lang.text("Вставить с типами…", "Paste with types…"),
                        Change::Paste(RangeMode::TypedValues),
                    );
                    if multi {
                        menu = item(
                            menu,
                            lang.text("Повторить образец…", "Repeat pattern…"),
                            Change::Paste(RangeMode::RepeatValues),
                        );
                    }
                    menu = item(
                        menu,
                        lang.text("Заполнить вниз…", "Fill down…"),
                        Change::Paste(RangeMode::FillDown),
                    );
                    menu = item(
                        menu,
                        lang.text("Заполнить вверх…", "Fill up…"),
                        Change::Paste(RangeMode::FillUp),
                    );
                    if across {
                        menu = item(
                            menu,
                            lang.text("Заполнить вправо…", "Fill right…"),
                            Change::Paste(RangeMode::FillRight),
                        );
                        menu = item(
                            menu,
                            lang.text("Заполнить влево…", "Fill left…"),
                            Change::Paste(RangeMode::FillLeft),
                        );
                    }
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
                    (
                        lang.text("Копировать полные пути", "Copy absolute paths"),
                        TreeCopy::Absolute,
                    ),
                    (
                        lang.text("Копировать URI CheKakObs", "Copy CheKakObs URIs"),
                        TreeCopy::Uri(false),
                    ),
                    (
                        lang.text("Копировать URI Obsidian", "Copy Obsidian URIs"),
                        TreeCopy::Uri(true),
                    ),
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

    fn range_paths(
        &mut self,
        at: Location,
        id: &std::sync::Weak<()>,
        cx: &App,
    ) -> Result<(Vec<String>, Geometry, [Cell; 3]), &'static str> {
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
        Ok((
            paths,
            std::rc::Rc::downgrade(&selection.geometry),
            [selection.anchor, selection.head, selection.cursor],
        ))
    }

    pub(super) fn range_files(
        &mut self,
        at: Location,
        id: &std::sync::Weak<()>,
        action: Action,
        pending: Option<&mut Option<FileRequest>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let (paths, geometry, cells) = self.range_paths(at, id, cx)?;
        let count = paths.len();
        if let Action::Copy(format) = action {
            let files = paths.iter().map(String::as_str).collect::<Vec<_>>();
            if !self.copy_tree_entries(&files, format, cx) {
                return Ok(json!({"dispatched":false,"copied":false,"error":self.status}));
            }
            return Ok(json!({"dispatched":true,"copied":true,"count":count}));
        }
        if self.file_host.is_none() && !matches!(at, Some((Host::Window(_), _))) {
            return self.apply_range_files(action, paths, w, cx);
        }
        let request = FileRequest {
            at,
            source: w.window_handle(),
            detached: self
                .file_host
                .as_ref()
                .map(|host| (host.path.clone(), cx.entity_id())),
            generation: id.clone(),
            geometry,
            cells,
            paths,
            action,
        };
        if let Some(slot) = pending {
            *slot = Some(request);
            return Ok(Value::Null);
        }
        if let Some(host) = &self.file_host {
            host.with_owner(move |d, w, cx| request.apply_menu_choice(d, w, cx), cx);
        } else if let Some((Host::Window(editor), _)) = at {
            let owner = self
                .window_blocks
                .get(&editor)
                .filter(|b| b.active && b.window == w.window_handle())
                .ok_or("Обновите окно заметки")?
                .owner;
            let desk = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |_, main, cx| {
                    let _ = desk.update(cx, |d, cx| request.apply_menu_choice(d, main, cx));
                });
            });
        }
        Ok(Value::Null)
    }

    fn apply_range_files(
        &mut self,
        action: Action,
        paths: Vec<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if self.jump_busy(cx)
            || cx.has_active_drag()
            || self.mcp_dialog_open()
            || self.mark_edit.is_some()
            || self.deleting.is_some()
            || self.rename.is_some()
            || self.picker.is_some()
            || !self.workspace.bases
        {
            return Err("Завершите операцию в главном окне");
        }
        let count = paths.len();
        let first = paths.first().ok_or("Нет выделенных файлов")?.clone();
        let mut expanded = self.collapsed.clone();
        for path in &paths {
            self.v
                .expand_tree_path(path, &mut expanded)
                .map_err(|_| "Обновите список файлов")?;
        }
        let reply = match action {
            Action::Bookmark if self.workspace.bookmarks_enabled => {
                self.place_marks(
                    paths.into_iter().map(vault::MarkItem::File).collect(),
                    w,
                    cx,
                );
                let form = self.mark_edit.as_ref().filter(|edit| edit.in_window(w));
                let included = form.map_or(0, |edit| edit.items.len());
                json!({"dispatched":form.is_some(),"queued":false,"count":count,
                    "formOpen":form.is_some(),"formCount":included,"skipped":count-included,
                    "editingExisting":form.is_some_and(|edit|edit.key.is_some())})
            }
            Action::Show if self.workspace.files_enabled => {
                self.collapsed = expanded;
                self.reveal_tree_path(first.clone(), w, cx);
                self.selection.files = paths.into_iter().collect();
                self.selection.anchor = Some(first);
                self.tree_focus.focus(w, cx);
                json!({"dispatched":true,"queued":false,"count":count,
                    "selectedCount":self.selection.files.len(),"anchor":self.selection.anchor})
            }
            _ => return Err("Включите проводник или закладки"),
        };
        cx.notify();
        Ok(reply)
    }
}
