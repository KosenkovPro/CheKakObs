use super::*;
use popout::linked::Linked;
use std::rc::Rc;

impl Desk {
    pub(super) fn new_note_tab(
        &mut self,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.guard_file_edit(cx) {
            return Err("Завершите правку файла перед открытием вкладки".into());
        }
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return Err("Завершите ввод перед открытием вкладки".into());
        }
        let existing = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == path);
        if let Some(t) = existing {
            let from = self
                .selected_link(false)
                .filter(|l| l.source == t.e.entity_id());
            let view = self
                .duplicate_view(t.e.entity_id(), from.map(Rc::as_ref), cx)
                .ok_or("Дождитесь открытия исходной заметки")?;
            let link = self
                .restore_mirrors([(0, vault::Visit::At(Box::new(view)))].into(), 1)
                .remove(&0)
                .ok_or("Источник заметки недоступен")?;
            let origin = self.visit(cx);
            self.dismiss_picker(w, cx);
            self.main_links[0].insert_link(self.empty_tabs.len(), Some(link.clone()));
            self.show_empty(None, w, cx);
            if let Some(input) = link.prepare(self, cx) {
                let editor = link.sync_editor(input, w, cx);
                editor.update(cx, |e, cx| e.focus(w, cx));
            }
            self.visit_document(&path);
            if let Some(origin) = origin {
                self.back.push(origin);
            }
            self.ahead.clear();
        } else {
            // Validate before dismissing the picker or changing selection.
            let note = self.read_note_for_tab(&path)?;
            self.dismiss_picker(w, cx);
            self.dispatch(Cmd::Open(path), Some(PreparedOpen::NewTab(note)), w, cx);
        }
        Ok(())
    }

    pub(super) fn return_to_link(
        &mut self,
        serial: u64,
        view: vault::View,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<bool> {
        if !self.guard_file_edit(cx) {
            return Err("Завершите правку файла перед переходом".into());
        }
        let path = view.path.clone();
        let found = self.main_links[0]
            .links
            .iter()
            .find(|(_, l)| l.visit_id == serial && l.path(self) == path)
            .map(|(&i, l)| (i, l.clone()));
        let (slot, link) = if let Some(found) = found {
            found
        } else {
            // A closed view can be recreated from metadata. Never move a
            // different group's tab or apply its coordinates to the writer.
            if !self
                .tabs
                .iter()
                .chain(self.linked_sources.values())
                .any(|t| t.n.path == path)
            {
                let note = self.read_note_for_tab(&path)?;
                let tab = self.tab(note, w, cx);
                self.linked_sources.insert(tab.e.entity_id(), tab);
            }
            let visit = if self.has_link_serial(serial) {
                vault::Visit::At(Box::new(view.clone()))
            } else {
                vault::Visit::Linked {
                    linked: serial,
                    view: Box::new(view.clone()),
                }
            };
            let link = self
                .restore_mirrors([(0, visit)].into(), 1)
                .remove(&0)
                .ok_or("Связанный вид недоступен")?;
            (self.empty_tabs.len(), link)
        };
        let t = self
            .link_source(link.source)
            .ok_or("Источник заметки недоступен")?;
        if t.opening || t.e.read(cx).is_composing() {
            return Err("Дождитесь завершения ввода".into());
        }
        let input = link
            .prepare(self, cx)
            .ok_or("Не удалось открыть связанный вид")?;
        let editor = link.sync_editor(input, w, cx);
        let exact = self
            .v
            .buffer_revision(&t.n, &editor.read(cx).value())
            .is_ok_and(|r| r == view.revision);
        if slot == self.empty_tabs.len() {
            self.main_links[0].insert_link(slot, Some(link.clone()));
            self.empty_tabs.push(false);
        }
        self.show_empty(Some(slot), w, cx);
        if exact {
            link.queue_folds(&view, cx);
            groups::restore_editor(&editor, &view, cx);
        } else {
            self.status = format!("Заметка изменилась · прежняя позиция пропущена · {path}");
        }
        editor.update(cx, |e, cx| e.focus(w, cx));
        self.visit_document(&path);
        Ok(exact)
    }

    pub(super) fn duplicate_main_link(&self, cx: &App) -> Option<Rc<Linked>> {
        let link = self.selected_link(false);
        let source = link
            .map(|l| l.source)
            .or_else(|| self.tabs.get(self.active).map(|t| t.e.entity_id()))?;
        let view = self.duplicate_view(source, link.map(Rc::as_ref), cx)?;
        self.restore_mirrors([(0, vault::Visit::At(Box::new(view)))].into(), 1)
            .remove(&0)
    }

    pub(super) fn selected_link(&self, other: bool) -> Option<&Rc<Linked>> {
        let i = if other {
            self.split
                .as_ref()?
                .state
                .empty_tabs
                .iter()
                .position(|&a| a)?
        } else {
            self.empty_index()?
        };
        self.main_links[other as usize].links.get(&i)
    }

    pub(super) fn pane_link(&self, target: PaneTarget) -> Option<&Rc<Linked>> {
        match target {
            PaneTarget::Active => self.selected_link(false),
            PaneTarget::Secondary => self.selected_link(true),
            PaneTarget::Branch(_) => {
                let p = target.pane(self)?;
                let slot = p.state.empty_tabs.iter().position(|&b| b)?;
                p.branch_links.links.get(&slot)
            }
        }
    }

    pub(super) fn linked_editor(&self, owner: EntityId) -> Option<Entity<EditorState>> {
        self.selected_link(false)
            .filter(|l| l.source == owner)?
            .editor()
    }

    pub(super) fn reveal_link_range(
        &self,
        owner: EntityId,
        range: std::ops::Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.linked_editor(owner) else {
            return;
        };
        editor.update(cx, |e, cx| {
            if e.text().try_slice(range.clone()).is_err() {
                return;
            }
            for at in [range.start, range.end] {
                let row = e.text().byte_to_line_idx(at, ropey::LineType::LF);
                e.unfold_at(gpui_component::input::Position::new(row as u32, 0), cx);
            }
            e.set_selected_range(range, cx);
            e.focus(w, cx);
        });
    }

    pub(super) fn focused_link_target(&self, w: &Window, cx: &App) -> Option<PaneTarget> {
        let branches = self
            .grid
            .branches
            .iter()
            .map(|(_, p)| PaneTarget::Branch(p.mirror.entity_id()));
        [PaneTarget::Active, PaneTarget::Secondary]
            .into_iter()
            .chain(branches)
            .find(|&target| {
                self.pane_link(target)
                    .and_then(|l| l.editor())
                    .is_some_and(|e| e.read(cx).focus_handle(cx).is_focused(w))
            })
    }

    pub(super) fn sync_main_links(&self, w: &mut Window, cx: &mut Context<Self>) {
        let branches = self
            .grid
            .branches
            .iter()
            .map(|(_, p)| PaneTarget::Branch(p.mirror.entity_id()));
        for target in [PaneTarget::Active, PaneTarget::Secondary]
            .into_iter()
            .chain(branches)
        {
            if let Some(link) = self.pane_link(target)
                && let Some(input) = link.prepare(self, cx)
            {
                link.sync_editor(input, w, cx);
            }
        }
    }

    pub(super) fn linked_command(
        &self,
        link: &Linked,
        mode: crate::navigation::LinkOpen,
        click: Option<(usize, Modifiers, Point<Pixels>)>,
        cx: &App,
    ) -> vault::Result<Cmd> {
        self.linked_input(link, cx).and_then(|(from, editor)| {
            let e = editor.read(cx);
            let text = e.value();
            if let Some((at, mods, position)) = click {
                let selection = [(at..at, false)];
                // linked_click already resolved this caret against the mirror.
                if at > e.text().len() || e.is_composing() {
                    return Err("Укажите ссылку в тексте".into());
                }
                let row = e.text().byte_to_line_idx(at, ropey::LineType::LF);
                let contains = |range| crate::live::inline_contains(e, row, &range, position);
                match vault::cursor_link_where(&text, &selection, contains) {
                    Ok(dest) => Ok(Cmd::clicked_link(from, dest, mods, true)),
                    Err(err) => {
                        if !mods.alt
                            && self.workspace.search_enabled
                            && let Ok((range, name)) = vault::cursor_tag(&text, &selection)
                            && contains(range)
                        {
                            return Ok(Cmd::SearchTag(name, mods.shift));
                        }
                        Err(err)
                    }
                }
            } else {
                let dest = vault::cursor_link(&text, &e.selections())?;
                Ok(mode.command(from, dest))
            }
        })
    }

    pub(super) fn linked_click(
        mirror: &Entity<EditorState>,
        event: &ClickEvent,
        cx: &App,
    ) -> Option<(usize, Modifiers, Point<Pixels>)> {
        use gpui_component::input::InputHitArea;
        let ClickEvent::Mouse(mouse) = event else {
            return None;
        };
        let mods = event.modifiers();
        let down = &mouse.down;
        let pos = event.position();
        if !crate::hotkeys::primary(mods)
            || down.button != MouseButton::Left
            || down.click_count != 1
            || down.modifiers != mods
            || (pos.x - down.position.x).abs() > px(3.)
            || (pos.y - down.position.y).abs() > px(3.)
        {
            return None;
        }
        let e = mirror.read(cx);
        let hit = e.hit_test(down.position)?;
        let InputHitArea::Text { offset, .. } = hit.area else {
            return None;
        };
        if hit.spacer
            || offset > e.text().len()
            || hit.row? != e.text().byte_to_line_idx(offset, ropey::LineType::LF)
        {
            return None;
        }
        Some((offset, mods, down.position))
    }

    pub(super) fn find_linked_note(&self, link: &Linked, w: &mut Window, cx: &mut App) -> bool {
        if self.review.is_some() || self.move_progress.is_some() {
            return false;
        }
        let Ok((_, editor)) = self.linked_input(link, cx) else {
            return false;
        };
        editor.update(cx, |e, cx| {
            e.focus(w, cx);
            e.open_search(false, cx);
        });
        true
    }

    pub(super) fn linked_input(
        &self,
        link: &Linked,
        cx: &App,
    ) -> vault::Result<(String, Entity<EditorState>)> {
        let t = self
            .link_source(link.source)
            .ok_or("Источник заметки недоступен")?;
        let editor = link
            .editor()
            .ok_or("Дождитесь открытия связанной вкладки")?;
        let writer = t.e.read(cx);
        if t.opening
            || t.conflict.is_some()
            || writer.is_composing()
            || editor.read(cx).is_composing()
        {
            return Err("Завершите ввод или разрешите конфликт заметки".into());
        }
        if editor.read(cx).text() != writer.committed_text() {
            return Err("Дождитесь обновления связанной вкладки".into());
        }
        Ok((t.n.path.clone(), editor))
    }

    pub(super) fn follow_linked_cursor(
        &mut self,
        target: PaneTarget,
        mode: crate::navigation::LinkOpen,
        click: Option<(usize, Modifiers, Point<Pixels>)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.review.is_some() || self.move_progress.is_some() || self.picker.is_some() {
            return;
        }
        let Some(link) = self.pane_link(target).cloned() else {
            return;
        };
        let resolved = self.linked_command(&link, mode, click, cx);
        match resolved {
            Ok(cmd) => {
                if target.focus(self, w, cx)
                    && self
                        .selected_link(false)
                        .is_some_and(|l| Rc::ptr_eq(l, &link))
                {
                    self.action(cmd, w, cx);
                }
            }
            Err(message) => {
                self.status = message;
                cx.notify();
            }
        }
    }

    pub(super) fn follow_linked_fragment(
        &mut self,
        path: &str,
        dest: &str,
        remember: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(link) = self.selected_link(false).filter(|l| l.path(self) == path) else {
            return false;
        };
        let owner = link.source;
        let editor = match self.linked_input(link, cx) {
            Ok((_, editor)) => editor,
            Err(message) => {
                self.status = message;
                return true;
            }
        };
        let Some(row) =
            self.main_fragment_row(editor.entity_id(), &editor.read(cx).value(), dest, w, cx)
        else {
            return true;
        };
        let e = editor.read(cx);
        let lf = ropey::LineType::LF;
        if row as usize > e.text().byte_to_line_idx(e.text().len(), lf) {
            return true;
        }
        let at = e.text().line_to_byte_idx(row as usize, lf);
        if remember
            && !matches!(e.selections().as_slice(), [(r, _)] if r == &(at..at))
            && let Some(origin) = self.visit(cx)
        {
            self.back.push(origin);
            self.ahead.clear();
        }
        self.reveal_link_range(owner, at..at, w, cx);
        true
    }

    pub(crate) fn focus_link_source(
        &mut self,
        source: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(t) = self.link_source(source).filter(|t| !t.opening) else {
            return false;
        };
        if let Some(h) = t.popout {
            self.select_window(h, source, cx);
        } else {
            let path = t.n.path.clone();
            w.activate_window();
            self.action(Cmd::Open(path), w, cx);
        }
        true
    }

    pub(crate) fn link_tool(
        &self,
        id: impl Into<ElementId>,
        icon: Icon,
        label: &'static str,
        tip: String,
    ) -> Stateful<Div> {
        let hover = self.chrome_hover();
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .flex_none()
            .size(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child(self.glyph(icon, 18.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
    }

    pub(crate) fn linked_warning(
        &self,
        link: &Linked,
        bind: impl FnOnce(Stateful<Div>, conflict::ConflictTarget) -> Stateful<Div>,
    ) -> Option<Div> {
        let message = self.link_source(link.source)?.conflict.as_ref()?.clone();
        let hover = self.chrome_hover();
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .min_w_0()
            .gap_2()
            .px_3()
            .py_1()
            .child(self.tab_warning())
            .child(
                div()
                    .id(("linked-warning", link.visit_id))
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .truncate()
                    .child(message.clone())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(message.clone()).build(w, cx)
                    }),
            );
        Some(
            if let Some(target) = self.open_conflict_target(link.source) {
                let label = target.label(self.appearance.language);
                let button = div()
                    .id(("compare-linked", link.visit_id))
                    .role(Role::Button)
                    .aria_label(label)
                    .cursor_pointer()
                    .flex_none()
                    .text_sm()
                    .text_color(self.accent())
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .hover(move |d| d.bg(hover))
                    .child(label);
                row.child(bind(button, target))
            } else {
                row
            },
        )
    }

    pub(super) fn main_link_view(
        &self,
        link: &Rc<Linked>,
        target: PaneTarget,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let breadcrumb = note_path::NotePath::linked(self, target, link, cx);
        let source = link.source;
        let expected = Rc::downgrade(link);
        let edit = expected.clone();
        let writer = expected.clone();
        let edit_here = lang.text("Редактировать здесь", "Edit here");
        let label = hotkeys::Command::lookup(&Cmd::Read)
            .map(|cmd| {
                cmd.view_label(
                    &self.workspace,
                    lang,
                    hotkeys::CommandView::linked(link.pinned.get()),
                )
            })
            .unwrap_or_else(|| edit_here.into());
        let pin = if link.pinned.get() {
            lang.text("Открепить вкладку", "Unpin tab")
        } else {
            lang.text("Закрепить вкладку", "Pin tab")
        };
        let mut body = div().flex().flex_col().flex_1().min_h_0().min_w_0().child(
            div()
                .flex()
                .items_center()
                .min_w_0()
                .flex_none()
                .h(px(36.))
                .mb_2()
                .when(self.workspace.header, |row| {
                    self.file_bar(row)
                        .child(self.pane_tool(target, 12, Icon::Back, Cmd::GoBack, cx))
                        .child(self.pane_tool(target, 13, Icon::Forward, Cmd::GoForward, cx))
                        .child(breadcrumb.trail())
                })
                .when(!self.workspace.header, |row| row.child(div().flex_1()))
                .when(self.linked_sources.contains_key(&source), |row| {
                    row.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(self.muted_text())
                            .child(lang.text(
                                "Сохранённая версия · редактор закрыт",
                                "Saved version · editor closed",
                            )),
                    )
                })
                .child(
                    self.link_tool(
                        ("main-link-edit", link.visit_id),
                        Icon::New,
                        edit_here,
                        label,
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.pane_link(target)
                            .is_some_and(|l| edit.ptr_eq(&Rc::downgrade(l)))
                        {
                            s.edit_main_link(target, w, cx);
                        }
                    })),
                )
                .child(
                    self.link_tool(
                        ("main-link-pin", link.visit_id),
                        Icon::PinView,
                        pin,
                        pin.into(),
                    )
                    .when(link.pinned.get(), |d| d.bg(self.panel_active()))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(current) = s.pane_link(target)
                            && expected.ptr_eq(&Rc::downgrade(current))
                        {
                            current.pinned.set(!current.pinned.get());
                            cx.notify();
                        }
                    })),
                )
                .child(
                    self.link_tool(
                        ("main-link-writer", link.visit_id),
                        Icon::SwitchEditor,
                        lang.text("К редактору", "Back to editor"),
                        lang.text("К редактору", "Back to editor").into(),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.pane_link(target)
                            .is_some_and(|l| writer.ptr_eq(&Rc::downgrade(l)))
                        {
                            s.focus_link_source(source, w, cx);
                        }
                    })),
                ),
        );
        let check = Rc::downgrade(link);
        if let Some(row) = self.linked_warning(link, |button, conflict| {
            button.on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                if s.pane_link(target)
                    .is_some_and(|l| check.ptr_eq(&Rc::downgrade(l)))
                {
                    s.inspect_conflict(&conflict, w, cx);
                }
            }))
        }) {
            body = body.child(row);
        }
        let Some(editor) = link.editor() else {
            return body.child(lang.text(
                "Источник связанного вида недоступен",
                "Linked note source unavailable",
            ));
        };
        let pointer = Rc::downgrade(link);
        let mirror = editor.clone();
        let pane_width = target
            .pane(self)
            .map_or(&self.pane_width, |p| &p.pane_width);
        let note_width = self.note_width(self.note_metrics, pane_width);
        body.child(
            pane_width
                .measure(crate::note_path::linked_body(&self.appearance), self)
                .child(
                    link.editor_container(
                        cx.weak_entity(),
                        cx.listener(move |s, command, w, cx| {
                            let Some(link) = s.pane_link(target).cloned() else {
                                return;
                            };
                            let result =
                                s.mirror_card_command(&link, command, cx).and_then(|jump| {
                                    if let Some(jump) = jump {
                                        s.main_card_jump(target, &link, jump, w, cx)?;
                                    }
                                    Ok(())
                                });
                            if let Err(message) = result {
                                s.status = message.into();
                                cx.notify();
                            }
                        }),
                    )
                    .size_full()
                    .on_mouse_move(cx.listener(move |s, ev: &MouseMoveEvent, _, cx| {
                        if let Some(link) = s.pane_link(target).cloned() {
                            s.hover_mirror_card(&link, None, ev, cx);
                        }
                    }))
                    .capture_any_mouse_down(cx.listener(move |s, ev: &MouseDownEvent, w, cx| {
                        if let Some(link) = s.pane_link(target) {
                            link.press_marker(s, ev, cx);
                        }
                        if s.pane_link(target).is_some_and(|l| {
                            l.press_media(s, ev, cx)
                                || l.press_task(s, ev, cx)
                                || l.cards().is_some_and(|cards| cards.press(ev))
                        }) {
                            cx.stop_propagation();
                            w.prevent_default();
                        }
                    }))
                    .capture_any_mouse_up(cx.listener(move |s, ev: &MouseUpEvent, w, cx| {
                        let Some(link) = s.pane_link(target).cloned() else {
                            return;
                        };
                        if let Some(press) = link.release_media(s, ev, cx) {
                            cx.stop_propagation();
                            w.prevent_default();
                            s.activate_media(target, press, w, cx);
                            return;
                        }
                        if let Some(task) = link.release_task(ev, cx) {
                            cx.stop_propagation();
                            w.prevent_default();
                            s.main_mirror_task(target, task, w, cx);
                            return;
                        }
                        if let Some(visit) = link.release_visual(s, ev, cx) {
                            cx.stop_propagation();
                            w.prevent_default();
                            s.main_mirror_marker(target, visit, w, cx);
                            return;
                        }
                        let Some((page, action)) = link.cards().and_then(|cards| cards.release(ev))
                        else {
                            return;
                        };
                        cx.stop_propagation();
                        w.prevent_default();
                        let result = s
                            .mirror_card_click(&link, page, action, cx)
                            .and_then(|cmd| {
                                if let Some(cmd) = cmd {
                                    s.main_card_jump(target, &link, cmd, w, cx)?;
                                }
                                Ok(())
                            });
                        if let Err(message) = result {
                            s.status = message.into();
                            cx.notify();
                        }
                    }))
                    .on_action(
                        cx.listener(move |s, action: &editor_menu::PaneCommand, w, cx| {
                            s.run_pane_menu(target, action, w, cx);
                        }),
                    )
                    .on_action(
                        cx.listener(move |s, action: &popout::linked::Correction, w, cx| {
                            s.correct_pane_word(target, action, w, cx);
                        }),
                    )
                    .on_action(cx.listener(move |s, action: &editor_menu::Run, w, cx| {
                        let Some(link) = s.pane_link(target) else {
                            return;
                        };
                        let origin = (target == PaneTarget::Active && action.heading_jump())
                            .then(|| s.visit(cx))
                            .flatten();
                        let result = s.run_link_menu(link, action, w, cx);
                        if let Some(old) = origin
                            && result.is_ok()
                        {
                            s.back.push(old);
                            s.ahead.clear();
                        }
                        s.status = result.unwrap_or_else(|e| e);
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                        if !s
                            .pane_link(target)
                            .is_some_and(|l| pointer.ptr_eq(&Rc::downgrade(l)))
                        {
                            return;
                        }
                        if let Some(visit) = s.pane_link(target).and_then(|l| l.take_marker(event))
                        {
                            cx.stop_propagation();
                            s.main_mirror_marker(target, visit, w, cx);
                            return;
                        }
                        let Some(click) = Self::linked_click(&mirror, event, cx) else {
                            return;
                        };
                        cx.stop_propagation();
                        s.follow_linked_cursor(
                            target,
                            crate::navigation::LinkOpen::Current,
                            Some(click),
                            w,
                            cx,
                        );
                    }))
                    .when(self.workspace.readable, |d| d.max_w(note_width))
                    .when(self.appearance.font_wheel, |d| {
                        d.relative()
                            .child(crate::font_wheel::capture(cx.weak_entity(), None))
                    })
                    .child(
                        Editor::new(&editor)
                            .context_menu(editor_menu::linked_menu(
                                cx.weak_entity(),
                                link.source,
                                editor.downgrade(),
                                lang,
                            ))
                            .readonly(true)
                            .size_full()
                            .appearance(false)
                            .bordered(false)
                            .map(crate::fonts::note_style(self.appearance.mono))
                            .text_size(px(self.appearance.note_font() as f32))
                            .when_some(self.appearance.note_line_height(), |d, h| {
                                d.line_height(relative(h))
                            })
                            .aria_label(lang.text(
                                "Связанная заметка · только чтение",
                                "Linked note · read only",
                            )),
                    )
                    .relative()
                    .children(link.table_layer(cx.weak_entity(), lang, None))
                    .child(Desk::mirror_property_layer(
                        Rc::downgrade(link),
                        cx.weak_entity(),
                        cx.listener(move |s, jump, w, cx| {
                            s.follow_mirror_property(target, jump, w, cx);
                        }),
                    )),
                ),
        )
    }

    pub(super) fn remember_link_or_empty(&mut self, other: bool, i: usize, cx: &App) -> usize {
        let place = reopen::Place::capture(self, other, i, true);
        let visual = place.visual;
        let quick = self.main_links[other as usize].quick_tabs.remove(&i);
        let link = self.main_links[other as usize].remove_link(i);
        if let Some(link) = &link {
            link.park(&self.v, &self.tabs, &self.linked_sources, cx);
            self.prune_linked_sources();
        }
        self.remember_closed(reopen::Closed::Blank(link, place, quick));
        visual
    }

    pub(super) fn keep_pinned_links(&mut self, keep: &str, cx: &App) {
        for i in (0..self.empty_tabs.len()).rev() {
            if self.main_links[0]
                .links
                .get(&i)
                .is_some_and(|l| l.pinned.get())
            {
                continue;
            }
            self.remember_link_or_empty(false, i, cx);
            self.empty_tabs.remove(i);
            self.empty_slots.remove(i);
        }
        let mut removed = Vec::new();
        let tabs = self.group_tabs();
        for (i, t) in tabs.iter().enumerate() {
            if !t.survives_close_others(keep) {
                removed.push(i);
            }
        }
        let remaining = tabs.len() - removed.len();
        for i in removed.into_iter().rev() {
            self.empty_slots.close_note(i);
        }
        self.empty_slots.retain_notes(remaining);
    }
    pub(super) fn snapshot_main_links(
        &self,
        row: &tabs::WindowRow,
        cx: &App,
    ) -> std::collections::BTreeMap<usize, vault::Visit> {
        row.links
            .iter()
            .filter_map(|(&i, link)| {
                let t = self.link_source(link.source)?;
                Some((i, link.snapshot(t, cx)))
            })
            .collect()
    }
}

impl Desk {
    fn range_visit(
        &self,
        owner: EntityId,
        text: gpui_component::input::Rope,
        range: std::ops::Range<usize>,
        cx: &App,
    ) -> Option<(String, vault::Visit)> {
        use ropey::extra::esoterica::ropes_are_instances;
        let t = self.link_source(owner)?;
        if t.e.read(cx).is_composing() || text.try_slice(range.clone()).is_err() {
            return None;
        }
        if !ropes_are_instances(&text, t.e.read(cx).committed_text())
            && text != *t.e.read(cx).committed_text()
        {
            return None;
        }
        let mut view = self.duplicate_view(owner, None, cx)?;
        view.table_anchor_right = None;
        view.selections = vec![(range.start, range.end, false)];
        view.set_text_anchor(Some((range.start, 0)));
        view.reading = Some(false);
        Some((t.n.path.clone(), vault::Visit::At(Box::new(view))))
    }

    pub(crate) fn place_source_range(
        &mut self,
        owner: EntityId,
        text: gpui_component::input::Rope,
        range: std::ops::Range<usize>,
        place: crate::search_panel::SearchPlace,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
            || self
                .link_source(owner)
                .is_none_or(|t| t.opening || t.conflict.is_some())
            || !self.guard_file_edit(cx)
            || !self.sync(w, cx)
        {
            return Err("Завершите правку перед открытием источника".into());
        }
        let (path, visit) = self
            .range_visit(owner, text, range, cx)
            .ok_or("Источник изменился. Выберите вхождение заново")?;
        self.place_note_visit(&path, place, visit, w, cx)
    }

    pub(crate) fn duplicate_range(
        &mut self,
        owner: EntityId,
        text: gpui_component::input::Rope,
        range: std::ops::Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        let Some((_, visit)) = self.range_visit(owner, text, range, cx) else {
            return;
        };
        if let Err(message) = self.open_linked_visit(visit, w, cx) {
            self.status = message;
            cx.notify();
        }
    }

    pub(crate) fn open_linked_visit(
        &mut self,
        visit: vault::Visit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let link = self
            .restore_mirrors([(0, visit)].into(), 1)
            .remove(&0)
            .ok_or_else(|| {
                self.appearance
                    .language
                    .text("Источник заметки недоступен", "Source note unavailable")
                    .to_owned()
            })?;
        self.main_links[0].insert_link(self.empty_tabs.len(), Some(link));
        self.show_empty(None, w, cx);
        Ok(())
    }
}
