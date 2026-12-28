use super::*;
use crate::{
    bookmarks::{Rows, target_label},
    mark_edit::Drag,
};
use std::rc::Rc;
use vault::{Bookmark, MarkChange, MarkItem};

impl Popout {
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
        let (rows, item) = self
            .desk
            .read_with(cx, |d, cx| {
                if palette::Target::current(d, h) != Some(target)
                    || d.window_slides.contains_key(&h.window_id())
                {
                    return Err("Focus the requested note first");
                }
                d.checked_mark_open(a, cx)
            })
            .map_err(|_| "Workspace closed")??;
        self.visit_bookmark(&rows, item, a["duplicate"] == true, w, cx);
        Ok(serde_json::json!({"state":"dispatched"}))
    }
    fn visit_bookmark(
        &mut self,
        rows: &Rc<Rows>,
        item: MarkItem,
        duplicate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let Ok(true) = self.desk.read_with(cx, |d, _| {
            d.workspace.bookmarks_enabled
                && rows.current(d)
                && d.has_window(h)
                && d.mark_edit.is_none()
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
                    self.format_error = Some("Поиск выключен".into());
                    cx.notify();
                }
                return;
            }
            _ => {}
        }
        let desk = self.desk.clone();
        let owner = self.owner;
        let rows = rows.clone();
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if !d.workspace.bookmarks_enabled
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
                    let result = match item {
                        MarkItem::File(path) if d.v.contains_note(&path) => {
                            search::open_result(d, h, path, None, None, duplicate, true, main, cx)
                        }
                        MarkItem::File(path)
                            if d.v.is_board(&path)
                                || d.v.is_base(&path)
                                || d.v.local_media(&path).is_some() =>
                        {
                            d.open_quick_file(&path, true, main, cx)
                        }
                        MarkItem::File(_) => Err("Файл закладки недоступен".into()),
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

    pub(super) fn marks_view(&self, d: &Desk, h: AnyWindowHandle, cx: &Context<Self>) -> Div {
        let lang = d.appearance.language;
        let rows = d.visible_marks();
        let hover = d.selected();
        let accent = d.accent();
        let owner = self.owner;
        let current = d
            .window_blanks
            .get(&h.window_id())
            .and_then(|b| b.iter().position(|v| *v))
            .map_or_else(
                || d.window_tab(h).map(|t| t.n.path.clone()),
                |i| d.linked_tab(h, i).map(|l| l.path(d).to_owned()),
            );
        let mut panel = div()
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
                    .child(div().flex_1().text_color(accent).child(lang.text("Закладки", "Bookmarks")))
                    .when_some(d.fold_marks_button(&rows), |row, (button, fold)| {
                        let source = rows.clone();
                        row.child(button.on_click(cx.listener(move |p, _, _, cx| {
                            let _ = p.desk.update(cx, |d, cx| d.fold_marks(&source, fold, cx));
                        })))
                    })
                    .when_some(current, |row, path| {
                        row.child(
                            div()
                                .id("mark-window-tab")
                                .role(Role::Button)
                                .aria_label(lang.text("Добавить текущую заметку в закладки", "Bookmark current note"))
                                .cursor_pointer()
                                .px_2()
                                .rounded_md()
                                .hover(move |b| b.bg(hover))
                                .child("+")
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(
                                        lang.text("Текущая заметка в закладки…", "Bookmark current note…"),
                                    )
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(move |p, _, _, cx| {
                                    let path = path.clone();
                                    let desk = p.desk.clone();
                                    cx.defer(move |cx| {
                                        let _ = owner.update(cx, |_, main, cx| {
                                            let _ = desk.update(cx, |d, cx| {
                                                if !d.workspace.bookmarks_enabled
                                                    || !d.has_window(h)
                                                    || !d.v.contains_note(&path)
                                                    || d.mark_edit.is_some()
                                                    || d.picker.is_some()
                                                    || d.jump_busy(cx)
                                                {
                                                    return;
                                                }
                                                d.place_marks(vec![MarkItem::File(path)], main, cx);
                                                main.activate_window();
                                            });
                                        });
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
            return panel.child(div().p_2().child(lang.text("Пока нет закладок", "No bookmarks yet")));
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
                                MarkItem::Target(m) => target_label(m),
                                MarkItem::Group(_) => row.title.clone(),
                            };
                            let label = if group {
                                format!("{}  {}", if row.folded { "▸" } else { "▾" }, row.title)
                            } else if !row.title.is_empty() {
                                row.title.clone()
                            } else {
                                fallback.trim_end_matches(".md").to_owned()
                            };
                            let drag = Drag {
                                snapshot: Rc::downgrade(&rows),
                                item: key.clone(),
                                label: label.clone(),
                            };
                            let owner = _p.desk.clone();
                            let transfer = drag.clone();
                            let target = key.clone();
                            let snapshot = rows.clone();
                            Some(
                                div()
                                    .id(("window-mark", *i))
                                    .h(px(32.))
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .pl(px((row.depth.min(12) * 10 + 6) as f32))
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(move |b| b.bg(hover))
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
                                        p.visit_bookmark(
                                            &snapshot,
                                            key.clone(),
                                            m.control || m.platform,
                                            w,
                                            cx,
                                        );
                                    }))
                                    .context_menu(move |menu, _, cx| {
                                        crate::bookmarks::transfer_menu(menu, &owner, &transfer, cx)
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
                .child(lang.text("Перетащите сюда для возврата в корень", "Drop here to move to the root"))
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
        let position = |text: &str| -> vault::Result<_> {
            let row = mark.row(text)?;
            let at = if row == 0 {
                0
            } else {
                text.match_indices('\n')
                    .nth(row as usize - 1)
                    .map(|(i, _)| i + 1)
                    .ok_or("Положение закладки изменилось")?
            };
            Ok((row, at..at))
        };
        let existing = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == path);
        if let Some(t) = existing {
            let hit = position(&t.e.read(cx).value())?;
            self.window_match(h, t.e.entity_id(), Some(hit), duplicate, cx)
        } else {
            let note = self.v.read(path)?;
            let hit = position(&note.text)?;
            self.open_window_source(h, note, hit, main, cx)
        }
    }
}
