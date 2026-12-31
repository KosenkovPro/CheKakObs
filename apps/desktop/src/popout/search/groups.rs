use super::*;

pub(super) struct Groups {
    pub(super) scroll: ListState,
    pub(super) collapsed: bool,
    pub(super) exceptions: std::collections::BTreeSet<String>,
    pub(super) choices: Vec<usize>,
    pub(super) rows: Vec<Row>,
    stamp: Arc<()>,
}
pub(super) struct Row {
    pub(super) group: usize,
    pub(super) line: Option<usize>,
    choice: usize,
}
impl Default for Groups {
    fn default() -> Self {
        Self {
            scroll: ListState::new(0, ListAlignment::Top, px(240.)),
            collapsed: false,
            exceptions: Default::default(),
            choices: vec![],
            rows: vec![],
            stamp: Arc::new(()),
        }
    }
}
impl Groups {
    pub(super) fn version(&self) -> std::sync::Weak<()> {
        Arc::downgrade(&self.stamp)
    }
    pub(super) fn clear(&mut self) {
        self.rows.clear();
        self.choices.clear();
        self.stamp = Arc::new(());
        self.scroll.reset(0);
    }
    pub(super) fn closed(&self, path: &str) -> bool {
        self.collapsed ^ self.exceptions.contains(path)
    }
    pub(super) fn build(&mut self, results: &vault::Results) {
        let top = self.scroll.logical_scroll_top();
        self.rows.clear();
        self.choices.clear();
        self.stamp = Arc::new(());
        for (group, g) in results.groups.iter().enumerate() {
            let choice = self.choices.len();
            let header = self.rows.len();
            self.rows.push(Row {
                group,
                line: None,
                choice,
            });
            if self.closed(&g.path) || g.lines.is_empty() {
                self.choices.push(header);
            } else {
                for line in 0..g.lines.len() {
                    let choice = self.choices.len();
                    self.choices.push(self.rows.len());
                    self.rows.push(Row {
                        group,
                        line: Some(line),
                        choice,
                    });
                }
            }
        }
        self.scroll
            .reset_with_uniform_height(self.rows.len(), px(32.));
        if top.item_ix < self.rows.len() {
            self.scroll.scroll_to(top)
        }
    }
    pub(super) fn reveal(&self, index: usize) {
        if let Some(&row) = self.choices.get(index) {
            self.scroll.scroll_to_reveal_item(row)
        }
    }
}
impl Panel {
    pub(super) fn regroup(&mut self) {
        self.enter = None;
        self.jump = Arc::new(());
        let Some(results) = &self.results else { return };
        if !self.waiting && self.anchor.is_none() {
            self.anchor = self
                .item(self.selected)
                .map(|(p, h)| search_panel::Anchor::new(p, h));
        }
        let old_row = self.groups.choices.get(self.selected).copied();
        self.groups.build(results);
        if !self.waiting {
            self.selected = self
                .anchor
                .as_ref()
                .and_then(|a| a.locate(results, |path| self.groups.closed(path)))
                .unwrap_or(0);
            if self.anchor.is_some() && self.groups.choices.get(self.selected).copied() != old_row {
                self.groups.reveal(self.selected);
            }
        }
    }
}
impl Popout {
    pub(super) fn result_row(
        &self,
        lang: vault::UiLanguage,
        i: usize,
        hover: Rgba,
        accent: Rgba,
        style: search_panel::Style,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = &self.search;
        let Some(row) = s.groups.rows.get(i) else {
            return div().into_any_element();
        };
        let Some(g) = s.results.as_ref().and_then(|r| r.groups.get(row.group)) else {
            return div().into_any_element();
        };
        let choice = row.choice;
        let header = row.line.is_none();
        let chosen = !s.waiting && choice == s.selected && s.groups.choices.get(choice) == Some(&i);
        let stamp = Arc::downgrade(&s.groups.stamp);
        let menu_stamp = stamp.clone();
        let popup = cx.weak_entity();
        let source = self
            .desk
            .read_with(cx, |d, _| d.result_source(&g.path))
            .unwrap_or_default();
        let menu = |button| {
            search_panel::result_menu(
                button,
                lang,
                source,
                g.path.clone(),
                row.line.and_then(|n| g.lines.get(n)),
                move |action: search_panel::ResultAction, w, cx| {
                    let _ = popup.update(cx, |p, cx| {
                        let s = &p.search;
                        if !s.visible
                            || s.waiting
                            || s.turning_group().is_some()
                            || s.input.read(cx).is_composing()
                            || !menu_stamp.ptr_eq(&Arc::downgrade(&s.groups.stamp))
                            || s.input.read(cx).value().trim() != s.last_query
                        {
                            return;
                        }
                        let Some((path, hit)) = s.item(choice) else {
                            return;
                        };
                        let hit = hit.as_ref().filter(|_| !header);
                        if let search_panel::ResultAction::Checked(part) = action {
                            if let Some(hit) = hit {
                                let origin = crate::preview::SearchSource::Results(
                                    menu_stamp.clone(),
                                    Some(w.window_handle()),
                                );
                                let _ = p.desk.update(cx, |d, cx| {
                                    d.copy_search_match(
                                        path,
                                        hit.clone(),
                                        origin,
                                        s.input.clone(),
                                        part,
                                        cx,
                                    )
                                });
                            }
                            return;
                        }
                        if matches!(action, search_panel::ResultAction::Copy(_)) {
                            let _ = p.desk.update(cx, |d, _| d.search_panel.match_copy = None);
                        }
                        let Ok(v) = p.desk.read_with(cx, |d, _| d.v.clone()) else {
                            return;
                        };
                        if let Some(open) = action.dispatch(&v, &path, hit, cx) {
                            p.open_search_item(choice, open, header, w, cx);
                        }
                    });
                },
            )
        };
        let fold = stamp.clone();
        let preview = stamp.clone();
        let preview_path = g.path.clone();
        let preview_row = row.line.and_then(|n| g.lines.get(n)).map(|hit| hit.row);
        let button = div()
            .id(("search-open", i))
            .map(|b| self.with_search_drag(b, Some(&g.path), cx))
            .role(Role::Button)
            .flex_1()
            .min_w_0()
            .cursor_pointer()
            .rounded_sm()
            .px_1()
            .py_1()
            .hover(move |b| b.bg(hover))
            .when(chosen, |b| b.bg(hover).text_color(accent))
            .on_mouse_move(cx.listener(move |p, e: &MouseMoveEvent, w, cx| {
                if p.search.waiting
                    || !preview.ptr_eq(&Arc::downgrade(&p.search.groups.stamp))
                    || p.search.input.read(cx).is_composing()
                    || p.search.input.read(cx).value().trim() != p.search.last_query
                {
                    return;
                }
                let origin =
                    crate::preview::SearchSource::Results(preview.clone(), Some(w.window_handle()));
                let _ = p.desk.update(cx, |d, cx| {
                    d.search_preview(&preview_path, preview_row, origin, e, cx)
                });
            }))
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .on_click(cx.listener(move |p, e: &ClickEvent, w, cx| {
                if stamp.ptr_eq(&Arc::downgrade(&p.search.groups.stamp)) {
                    p.open_search_item(
                        choice,
                        crate::search_panel::SearchOpen::from_modifiers(e.modifiers()),
                        header,
                        w,
                        cx,
                    )
                }
            }));
        let mut line = div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .bg(style.background);
        if let Some(hit) = row.line.and_then(|n| g.lines.get(n)) {
            let styled = style.excerpt(hit);
            return line
                .pl_2()
                .child(div().text_color(accent).child(format!("{}", hit.row + 1)))
                .child(menu(button.child(styled)))
                .into_any_element();
        }
        let path = g.path.clone();
        let closed = s.groups.closed(&path);
        if !g.lines.is_empty() {
            line = line.child(
                div()
                    .id(("search-fold", i))
                    .role(Role::Button)
                    .aria_label(if closed {
                        lang.text("Раскрыть совпадения", "Expand matches")
                    } else {
                        lang.text("Свернуть совпадения", "Collapse matches")
                    })
                    .cursor_pointer()
                    .px_1()
                    .py_1()
                    .hover(move |b| b.bg(hover))
                    .child(if closed { "▸" } else { "▾" })
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(move |p, _, _, cx| {
                        let s = &mut p.search;
                        if !fold.ptr_eq(&Arc::downgrade(&s.groups.stamp))
                            || s.input.read(cx).is_composing()
                            || s.input.read(cx).value().trim() != s.last_query
                        {
                            return;
                        }
                        if !s.groups.exceptions.remove(&path) {
                            s.groups.exceptions.insert(path.clone());
                        }
                        s.regroup();
                        cx.notify()
                    })),
            );
        }
        let full = g.path.clone();
        line.child(
            button
                .truncate()
                .child(crate::search_panel::path_label(
                    &g.path,
                    &g.path_matches,
                    None,
                    style.marker,
                ))
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                })
                .map(menu),
        )
        .when(
            !closed && !s.pending && (g.more_lines || g.line_offset > 0),
            |line| {
                let group = row.group;
                let token = Arc::downgrade(&s.groups.stamp);
                line.child(search_panel::excerpt_controls(
                    lang,
                    g,
                    group,
                    s.turning_group() == Some(group),
                    cx,
                    move |p, forward, cx| {
                        if token.strong_count() > 0 {
                            p.turn_excerpts(group, forward, cx);
                        }
                    },
                ))
            },
        )
        .child(div().text_color(accent).child(g.count.to_string()))
        .into_any_element()
    }
}

impl Popout {
    pub(super) fn turn_excerpts(&mut self, index: usize, forward: bool, cx: &mut Context<Self>) {
        let s = &mut self.search;
        if s.turning_group() == Some(index)
            || s.pending
            || !s.visible
            || s.input.read(cx).is_composing()
            || s.input.read(cx).value().trim() != s.last_query
        {
            return;
        }
        let Some(old) = s
            .results
            .as_ref()
            .and_then(|r| r.groups.get(index))
            .cloned()
        else {
            return;
        };
        if s.groups.closed(&old.path)
            || (forward && !old.more_lines)
            || (!forward && old.line_offset == 0)
        {
            return;
        }
        let Ok(Some((vault, extended))) = self.desk.read_with(cx, |d, _| {
            s.scope
                .as_ref()
                .filter(|scope| scope.current(d))
                .map(|_| (d.v.clone(), d.workspace.search.extended))
        }) else {
            return;
        };
        let stamp = Arc::downgrade(&s.groups.stamp);
        s.jump = Arc::new(());
        s.enter = None;
        let token = Arc::downgrade(&s.jump);
        s.turning = Some((index, token.clone()));
        cx.notify();
        let term = s.last_query.clone();
        let case = s.case;
        let selected = s.selected;
        let task = cx
            .background_executor()
            .spawn(async move { old.turn_page(&vault, &term, case, extended, forward) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |p, cx| {
                let s = &mut p.search;
                if !token.ptr_eq(&Arc::downgrade(&s.jump)) {
                    return;
                }
                s.turning = None;
                cx.notify();
                if stamp.strong_count() == 0
                    || s.selected != selected
                    || s.pending
                    || !s.visible
                    || s.input.read(cx).is_composing()
                    || s.input.read(cx).value().trim() != s.last_query
                    || !p
                        .desk
                        .read_with(cx, |d, _| {
                            s.scope.as_ref().is_some_and(|scope| scope.current(d))
                        })
                        .unwrap_or(false)
                {
                    return;
                }
                let Some(g) = s.results.as_mut().and_then(|r| r.groups.get_mut(index)) else {
                    return;
                };
                match result {
                    Err(message) => s.message = Some(message),
                    Ok(next) => {
                        s.message = None;
                        s.position = None;
                        s.waiting = false;
                        s.anchor = Some(search_panel::Anchor::new(
                            next.path.clone(),
                            next.lines.first().cloned(),
                        ));
                        *g = next;
                        s.regroup();
                        s.groups.reveal(s.selected);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
