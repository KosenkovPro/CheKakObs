use super::*;
use crate::search_panel::SearchOpen;
use crate::{
    bookmarks::{Rows, target_label},
    mark_edit::Drag,
};
use std::rc::Rc;
use vault::{Bookmark, MarkChange, MarkItem};

impl Popout {
    pub(super) fn marks_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::bookmarks::Step;
        if !self.marks || !self.mark_cursor.focus.is_focused(w) {
            return false;
        }
        let Some(desk) = self.desk.upgrade() else {
            return false;
        };
        let d = desk.read(cx);
        let rows = d.visible_marks();
        let step = self
            .mark_cursor
            .key(&rows, e, self.mark_cursor.page(&self.mark_scroll, d), d);
        if step.is_none() && !matches!(e.keystroke.key.as_str(), "enter" | "escape") {
            return false;
        }
        let lang = d.appearance.language;
        let blocked = d.jump_busy(cx)
            || d.mark_edit.is_some()
            || !d.workspace.bookmarks_enabled
            || cx.has_active_drag();
        cx.stop_propagation();
        w.prevent_default();
        if blocked {
            return true;
        }
        match step {
            Some(Step::Select(pos)) => self.mark_cursor.select(pos, &rows, &self.mark_scroll),
            Some(Step::Reveal(item)) => {
                if let Some(path) = crate::bookmarks::reveal::path(&item) {
                    let _ = self.reveal_bookmark(path, w, cx);
                }
            }
            Some(Step::Transfer(key)) => {
                desk.update(cx, |d, cx| d.transfer_mark_key(&rows, key, cx))
            }
            Some(Step::Copy(pos)) => {
                use crate::bookmarks::clipboard;
                let row = &rows.rows[pos].1;
                clipboard::copy_default(row, lang, cx);
            }
            Some(Step::Edit(item)) => desk.update(cx, |d, cx| {
                d.change_mark(crate::mark_edit::Action::Rename(item), w, cx);
                cx.notify();
            }),
            Some(Step::Fold(item) | Step::Open(item)) => {
                let m = e.keystroke.modifiers;
                self.visit_bookmark(&rows, item, SearchOpen::from_modifiers(m), w, cx);
            }
            Some(Step::Exit) => self.close_palette(w, cx),
            _ => {}
        }
        cx.notify();
        true
    }

    fn move_mark(
        &mut self,
        drag: &Drag,
        before: Option<MarkItem>,
        inside: bool,
        cx: &mut Context<Self>,
    ) {
        if before.as_ref() == Some(&drag.item) {
            return;
        }
        let _ = self.desk.update(cx, |d, cx| {
            if d.valid_mark_drag(drag) {
                d.organize_marks(
                    MarkChange::Move {
                        source: drag.item.clone(),
                        before,
                        inside,
                    },
                    cx,
                );
            }
        });
    }

    pub(super) fn mcp_visit_bookmark(
        &mut self,
        target: palette::Target,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if self.search.input.read(cx).is_composing()
            || self.blank.input.read(cx).is_composing()
            || self.palette.is_some()
            || self.picture.is_some()
            || self.field_sheet.is_some()
            || self.link_choice.is_some()
            || self.blank.quick.is_some()
        {
            return Err("Finish window input first");
        }
        let h = w.window_handle();
        let desk = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = desk.read(cx);
        if palette::Target::current(d, h) != Some(target)
            || d.window_slides.contains_key(&h.window_id())
            || !d.has_window(h)
        {
            return Err("Focus the requested tab first");
        }
        let reading =
            matches!(target, palette::Target::Editor(id) if self.readers.contains_key(&id));
        if name == "desktop_bookmarks" {
            let mut out =
                d.read_bookmarks(a, &self.mark_cursor, &self.mark_scroll, self.marks, w, cx)?;
            if reading && let Some(obj) = out.as_object_mut() {
                obj.remove("cursor");
            }
            return Ok(out);
        }
        if reading && matches!(a["operation"].as_str(), Some("heading" | "block")) {
            return Err("Switch to editing first");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        if matches!(
            op,
            "file"
                | "folder"
                | "heading"
                | "block"
                | "tabs"
                | "group"
                | "edit"
                | "remove"
                | "set"
                | "apply"
                | "cancel"
        ) {
            return desk.update(cx, |d, cx| d.mcp_bookmarks(name, a, w, cx));
        }
        if op != "open" && !self.marks {
            return Err("Show bookmarks first");
        }
        if op == "reveal" {
            let path = d.checked_bookmark_reveal(a, cx)?;
            self.reveal_bookmark(&path, w, cx)?;
            return Ok(serde_json::json!({"state":"revealed","path":path}));
        }
        if matches!(
            op,
            "copy" | "fold" | "foldAll" | "move" | "pickUp" | "cancelMove"
        ) {
            // These operations affect the shared tree and never create or edit a form.
            if d.mark_edit.is_some() {
                return Err("Finish the bookmark form first");
            }
            return desk.update(cx, |d, cx| d.mcp_bookmarks(name, a, w, cx));
        }
        if op != "open" {
            use crate::bookmarks::Step;
            let rows = d.check_mark_action(a, cx)?;
            match self
                .mark_cursor
                .command(&rows, &self.mark_scroll, d, a, w)?
            {
                Step::Select(pos) => self.mark_cursor.select(pos, &rows, &self.mark_scroll),
                Step::Focus => self.mark_cursor.focus.focus(w, cx),
                Step::Exit => self.close_palette(w, cx),
                Step::Scroll(y) => self
                    .mark_scroll
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(point(px(0.), -y)),
                Step::Fold(item) => {
                    let result = desk.update(cx, |d, cx| {
                        if d.save_mark_change(MarkChange::Fold(item), cx) {
                            None
                        } else {
                            Some(d.status.clone())
                        }
                    });
                    if let Some(error) = result {
                        return Ok(serde_json::json!({"state":"error","error":error}));
                    }
                }
                Step::Open(_)
                | Step::Edit(_)
                | Step::Copy(_)
                | Step::Transfer(_)
                | Step::Reveal(_) => return Err("Use an explicit bookmark index"),
            }
            cx.notify();
            return Ok(serde_json::json!({"state":"dispatched"}));
        }
        let (rows, item, open) = d.checked_mark_open(a, cx)?;
        self.visit_bookmark(&rows, item, open, w, cx);
        Ok(serde_json::json!({"state":"dispatched"}))
    }
    pub(crate) fn visit_bookmark(
        &mut self,
        rows: &Rc<Rows>,
        item: MarkItem,
        open: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let Ok(Some(open)) = self.desk.read_with(cx, |d, _| {
            (d.workspace.bookmarks_enabled
                && rows.current(d)
                && d.has_window(h)
                && d.mark_edit.is_none())
            .then(|| {
                if crate::bookmarks::open::supports(d, &item, open) {
                    open
                } else {
                    SearchOpen::Current
                }
            })
        }) else {
            return;
        };
        match &item {
            MarkItem::Group(_) => {
                let _ = self
                    .desk
                    .update(cx, |d, cx| d.organize_marks(MarkChange::Fold(item), cx));
                return;
            }
            MarkItem::Target(Bookmark::Folder(path)) if self.marks => {
                if self.reveal_bookmark(path, w, cx).is_err() {
                    self.format_error = self
                        .desk
                        .read_with(cx, |d, _| {
                            d.appearance.language.text(
                        "Не удалось показать папку. Проверьте путь и включите дерево файлов.",
                        "Cannot reveal folder. Check the path and enable the file explorer."
                    ).to_owned()
                        })
                        .ok();
                    cx.notify();
                }
                return;
            }
            MarkItem::Target(Bookmark::Search {
                term,
                case_sensitive,
            }) => {
                if self
                    .desk
                    .read_with(cx, |d, _| d.workspace.search_enabled)
                    .unwrap_or(false)
                {
                    self.saved_search(term.clone(), *case_sensitive, w, cx);
                } else {
                    self.format_error = self
                        .desk
                        .read_with(cx, |d, _| {
                            d.appearance
                                .language
                                .text("Поиск выключен", "Search is disabled")
                                .to_owned()
                        })
                        .ok();
                    cx.notify();
                }
                return;
            }
            _ => {}
        }
        let Some(target) = self
            .desk
            .read_with(cx, |d, _| palette::Target::current(d, h))
            .ok()
            .flatten()
        else {
            return;
        };
        let desk = self.desk.clone();
        let owner = self.owner;
        let rows = rows.clone();
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if !d.workspace.bookmarks_enabled
                        || palette::Target::current(d, h) != Some(target)
                        || d.window_slides.contains_key(&h.window_id())
                        || !rows.current(d)
                        || !d.has_window(h)
                        || d.jump_busy(cx)
                        || d.picker.is_some()
                        || d.mark_edit.is_some()
                        || d.rename.is_some()
                        || d.deleting.is_some()
                    {
                        return;
                    }
                    let duplicate = open == SearchOpen::Duplicate;
                    let result = match item {
                        ref item if matches!(open, SearchOpen::Place(_)) => {
                            let result = d.place_bookmark(item, open, main, cx);
                            if result.is_ok() && open != SearchOpen::WINDOW {
                                main.activate_window();
                            }
                            result
                        }
                        MarkItem::File(path) if d.v.contains_note(&path) => {
                            search::open_result(d, h, path, None, None, duplicate, true, main, cx)
                        }
                        MarkItem::File(path)
                            if d.v.is_board(&path)
                                || d.v.is_base(&path)
                                || d.v.local_media(&path).is_some() =>
                        {
                            if duplicate {
                                d.open_document_tab(&path, main, cx)
                            } else {
                                d.open_quick_file(&path, true, main, cx)
                            }
                        }
                        MarkItem::File(_) => Err(d
                            .appearance
                            .language
                            .text("Файл закладки недоступен", "Bookmark file unavailable")
                            .into()),
                        MarkItem::Target(
                            ref mark @ (Bookmark::Heading { ref path, .. }
                            | Bookmark::Block { ref path, .. }),
                        ) => d.window_mark_position(h, path, mark, duplicate, main, cx),
                        MarkItem::Target(mark) => {
                            d.action(Cmd::VisitMark(mark), main, cx);
                            main.activate_window();
                            Ok(())
                        }
                        MarkItem::Group(_) => return,
                    };
                    let _ = this.update(cx, |p, cx| {
                        p.format_error = result.err();
                        cx.notify();
                    });
                    cx.notify();
                });
            });
        });
    }

    pub(super) fn marks_view(
        &self,
        d: &Desk,
        h: AnyWindowHandle,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let lang = d.appearance.language;
        let rows = d.visible_marks();
        let style = crate::tree_style::Style::new(d);
        let hover = d.selected();
        let accent = d.accent();

        let tab = palette::Target::current(d, h);
        let current = d
            .window_blanks
            .get(&h.window_id())
            .and_then(|b| b.iter().position(|v| *v))
            .map_or_else(
                || d.window_tab(h).map(|t| t.n.path.clone()),
                |i| d.linked_tab(h, i).map(|l| l.path(d).to_owned()),
            );
        let mut panel = div()
            .id("window-bookmark-focus")
            .track_focus(&self.mark_cursor.focus)
            .tab_index(0)
            .flex_1()
            .flex()
            .flex_col()
            .min_h_0()
            .w_full()
            .bg(d.panel())
            .px_2()
            .py_1()
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .py_1()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .text_color(accent)
                            .child(lang.text("Закладки", "Bookmarks")),
                    )
                    .when_some(d.fold_marks_button(&rows), |row, (button, fold)| {
                        let source = rows.clone();
                        row.child(button.on_click(cx.listener(move |p, _, _, cx| {
                            let _ = p.desk.update(cx, |d, cx| d.fold_marks(&source, fold, cx));
                        })))
                    })
                    .child(
                        div()
                            .id("new-window-bookmark-group")
                            .role(Role::Button)
                            .aria_label(lang.text("Новая группа", "New group"))
                            .cursor_pointer()
                            .px_2()
                            .rounded_md()
                            .hover(move |b| b.bg(hover))
                            .child(Desk::colored_glyph(Icon::FolderPlus, 15., accent))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(
                                    lang.text("Новая группа", "New group"),
                                )
                                .build(w, cx)
                            })
                            .on_click(cx.listener({
                                let snapshot = rows.clone();
                                move |p, _, w, cx| {
                                    let _ = p.desk.update(cx, |d, cx| {
                                        if d.workspace.bookmarks_enabled
                                            && d.has_window(h)
                                            && snapshot.current(d)
                                            && !d.mcp_dialog_open()
                                            && !d.jump_busy(cx)
                                        {
                                            d.edit_mark(None, false, w, cx);
                                        }
                                    });
                                }
                            })),
                    )
                    .when_some(current.clone(), |row, path| {
                        row.child(
                            div()
                                .id("mark-window-tab")
                                .role(Role::Button)
                                .aria_label(lang.text(
                                    "Добавить текущую заметку в закладки",
                                    "Bookmark current note",
                                ))
                                .cursor_pointer()
                                .px_2()
                                .rounded_md()
                                .hover(move |b| b.bg(hover))
                                .child("+")
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(lang.text(
                                        "Текущая заметка в закладки…",
                                        "Bookmark current note…",
                                    ))
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(move |p, _, w, cx| {
                                    let _ = p.desk.update(cx, |d, cx| {
                                        if d.workspace.bookmarks_enabled
                                            && d.has_window(h)
                                            && palette::Target::current(d, h) == tab
                                            && d.v.contains_note(&path)
                                            && !d.mcp_dialog_open()
                                            && !d.jump_busy(cx)
                                        {
                                            d.place_marks(
                                                vec![MarkItem::File(path.clone())],
                                                w,
                                                cx,
                                            );
                                        }
                                    });
                                })),
                        )
                    })
                    .child(
                        div()
                            .id("close-window-marks")
                            .role(Role::Button)
                            .aria_label(lang.text("Закрыть закладки", "Close bookmarks"))
                            .cursor_pointer()
                            .px_2()
                            .rounded_md()
                            .hover(move |b| b.bg(hover))
                            .child("×")
                            .on_click(cx.listener(|p, _, w, cx| p.toggle_marks(w, cx))),
                    ),
            );
        panel = panel.children(d.transfer_bar(self.desk.clone()));
        if rows.rows.is_empty() {
            return panel.child(
                div()
                    .p_2()
                    .child(lang.text("Пока нет закладок", "No bookmarks yet")),
            );
        }
        panel = panel.child(
            uniform_list(
                "window-marks",
                rows.rows.len(),
                cx.processor(move |_p, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|index| {
                            let (i, row) = rows.rows.get(index)?;
                            let key = row.item.clone();
                            let group = key.group();
                            let fallback = match &key {
                                MarkItem::File(path) => path.clone(),
                                MarkItem::Target(m) => target_label(m, lang),
                                MarkItem::Group(_) => row.title.clone(),
                            };
                            let label = crate::bookmarks::clipboard::label(row, lang);
                            let drag = Drag {
                                snapshot: Rc::downgrade(&rows),
                                item: key.clone(),
                                label: label.clone(),
                            };
                            let desk = _p.desk.clone();
                            let transfer = drag.clone();
                            let target = key.clone();
                            let snapshot = rows.clone();
                            Some(
                                style
                                    .row_frame(
                                        div().id(("window-mark", *i)),
                                        row.depth,
                                        group,
                                        matches!(&key, MarkItem::File(path) if current.as_ref() == Some(path)),
                                        false,
                                        _p.mark_cursor.selected.as_ref() == Some(&key),
                                    )
                                    .role(Role::Button)
                                    .aria_label(label.clone())
                                    .cursor_pointer()
                                    .child(style.bookmark_icon(&key, row.folded))
                                    .child(div().min_w_0().flex_1().truncate().child(label))
                                    .tooltip(move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(fallback.clone())
                                            .build(w, cx)
                                    })
                                    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                                    .drag_over::<Drag>(move |b, _, w, _| {
                                        if group && !w.modifiers().shift {
                                            b.bg(hover).border_1().border_color(accent)
                                        } else {
                                            b.border_t_2().border_color(accent)
                                        }
                                    })
                                    .on_drop(cx.listener(move |p, drag: &Drag, w, cx| {
                                        p.move_mark(
                                            drag,
                                            Some(target.clone()),
                                            group && !w.modifiers().shift,
                                            cx,
                                        )
                                    }))
                                    .on_click(cx.listener(move |p, e: &ClickEvent, w, cx| {
                                        let m = e.modifiers();
                                        p.mark_cursor.selected = Some(key.clone());
                                        if group {
                                            p.mark_cursor.focus.focus(w, cx);
                                        }
                                        p.visit_bookmark(
                                            &snapshot,
                                            key.clone(),
                                            SearchOpen::from_modifiers(m),
                                            w,
                                            cx,
                                        );
                                    }))
                                    .context_menu(move |menu, _, cx| {
                                        crate::bookmarks::row_menu(
                                            menu,
                                            &desk,
                                            &transfer,
                                            Some(h),
                                            cx,
                                        )
                                    }),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.mark_scroll)
            .flex_1()
            .min_h_0()
            .w_full(),
        );
        panel.child(
            div()
                .id("window-root-marks")
                .text_xs()
                .py_2()
                .child(lang.text(
                    "Перетащите сюда для возврата в корень",
                    "Drop here to move to the root",
                ))
                .drag_over::<Drag>(move |b, _, _, _| b.border_t_2().border_color(accent))
                .on_drop(cx.listener(|p, drag: &Drag, _, cx| p.move_mark(drag, None, false, cx))),
        )
    }
}

impl Desk {
    fn window_mark_position(
        &mut self,
        h: AnyWindowHandle,
        path: &str,
        mark: &Bookmark,
        duplicate: bool,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let position = |text: &str| crate::bookmarks::open::position(mark, text);
        let existing = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == path);
        if let Some(t) = existing {
            if t.e.read(cx).is_composing() {
                return Err("Завершите ввод перед переходом к закладке".into());
            }
            let hit = position(&t.e.read(cx).value())?;
            self.window_match(h, t.e.entity_id(), Some(hit), duplicate, cx)
        } else {
            let note = self.read_note_for_tab(path)?;
            let hit = position(&note.text)?;
            self.open_window_source(h, note, hit, main, cx)
        }
    }
}
