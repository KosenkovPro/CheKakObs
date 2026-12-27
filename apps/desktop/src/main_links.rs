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
            let note = self.v.read(&path)?;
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
                let note = self.v.read(&path)?;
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
            self.main_links[0].insert_link(slot, Some(link));
            self.empty_tabs.push(false);
        }
        self.show_empty(Some(slot), w, cx);
        if exact {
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
            if let Some(link) = self.pane_link(target) {
                if let Some(input) = link.prepare(self, cx) {
                    link.sync_editor(input, w, cx);
                }
            }
        }
    }

    pub(super) fn linked_command(
        &self,
        link: &Linked,
        beside: bool,
        click: Option<(usize, Modifiers, Point<Pixels>)>,
        cx: &App,
    ) -> vault::Result<Cmd> {
        self.linked_input(link, cx).and_then(|(from, editor)| {
            let e = editor.read(cx);
            let text = e.value();
            if let Some((at, mods, position)) = click {
                let selection = [(at..at, false)];
                match vault::cursor_link(&text, &selection) {
                    Ok(dest) => Ok(Cmd::clicked_link(from, dest, mods, true)),
                    Err(err) => {
                        if !mods.alt
                            && self.workspace.search_enabled
                            && let Ok((range, name)) = vault::cursor_tag(&text, &selection)
                            && ((at > range.start && at < range.end)
                                || e.range_to_bounds(&range)
                                    .is_some_and(|b| b.contains(&position)))
                        {
                            return Ok(Cmd::SearchTag(name, mods.shift));
                        }
                        Err(err)
                    }
                }
            } else {
                let dest = vault::cursor_link(&text, &e.selections())?;
                Ok(if beside {
                    Cmd::LinkBeside(from, dest)
                } else {
                    Cmd::Link(from, dest)
                })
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
        if !(mods.control || mods.platform)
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
        beside: bool,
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
        let resolved = self.linked_command(&link, beside, click, cx);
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
        let e = editor.read(cx);
        let Some(row) = vault::fragment_row(&e.value(), dest) else {
            self.status = format!("Фрагмент не найден · {dest}");
            return true;
        };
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

    pub(super) fn main_link_view(
        &self,
        link: &Rc<Linked>,
        target: PaneTarget,
        cx: &Context<Self>,
    ) -> Div {
        let breadcrumb = note_path::NotePath::linked(self, target, link, cx);
        let source = link.source;
        let expected = Rc::downgrade(link);
        let edit = expected.clone();
        let writer = expected.clone();
        let label = hotkeys::Command::lookup(&Cmd::Read)
            .map(|cmd| cmd.label(&self.workspace))
            .unwrap_or_default();
        let pin = if link.pinned.get() {
            "Открепить"
        } else {
            "Закрепить"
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
                    row.child(self.pane_tool(target, 12, Icon::Back, Cmd::GoBack, cx))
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
                            .child("Сохранённая версия · редактор закрыт"),
                    )
                })
                .child(
                    self.link_tool(
                        ("main-link-edit", link.visit_id),
                        Icon::New,
                        "Редактировать здесь",
                        format!("Редактировать здесь · {label}"),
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
                        "К редактору",
                        "К редактору".into(),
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
        if let Some(message) = self.link_source(source).and_then(|t| t.conflict.as_ref()) {
            body = body.child(
                div()
                    .px_3()
                    .text_color(self.accent())
                    .child(message.clone()),
            );
        }
        let Some(editor) = link.editor() else {
            return body.child("Источник связанного вида недоступен");
        };
        let pointer = Rc::downgrade(link);
        let mirror = editor.clone();
        body.child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .justify_center()
                .px_3()
                .child(
                    div()
                        .size_full()
                        .id(("linked-note-body", link.visit_id))
                        .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                            if !s
                                .pane_link(target)
                                .is_some_and(|l| pointer.ptr_eq(&Rc::downgrade(l)))
                            {
                                return;
                            }
                            let Some(click) = Self::linked_click(&mirror, event, cx) else {
                                return;
                            };
                            cx.stop_propagation();
                            s.follow_linked_cursor(target, false, Some(click), w, cx);
                        }))
                        .when(self.workspace.readable, |d| {
                            d.max_w(px(self.workspace.readable_width() as f32))
                        })
                        .child(
                            Editor::new(&editor)
                                .readonly(true)
                                .size_full()
                                .appearance(false)
                                .bordered(false)
                                .font_family(crate::fonts::note(self.appearance.mono))
                                .text_size(px(self.appearance.font as f32))
                                .aria_label("Связанная заметка · только чтение"),
                        ),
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

    pub(super) fn keep_pinned_links(&mut self, cx: &App) {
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
            if !t.pinned && t.e != self.tabs[self.active].e {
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
    pub(crate) fn duplicate_range(
        &mut self,
        owner: EntityId,
        text: gpui_component::input::Rope,
        range: std::ops::Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use ropey::extra::esoterica::ropes_are_instances;
        if !self.guard_file_edit(cx) {
            return;
        }
        let Some(t) = self.link_source(owner) else {
            return;
        };
        if t.e.read(cx).is_composing() || text.try_slice(range.clone()).is_err() {
            return;
        }
        if !ropes_are_instances(&text, t.e.read(cx).committed_text())
            && text != *t.e.read(cx).committed_text()
        {
            return;
        }
        let Some(mut view) = self.duplicate_view(owner, None, cx) else {
            return;
        };
        view.selections = vec![(range.start, range.end, false)];
        view.scroll_anchor = Some((range.start, 0));
        view.reading = Some(false);
        if let Some(link) = self
            .restore_mirrors([(0, vault::Visit::At(Box::new(view)))].into(), 1)
            .remove(&0)
        {
            self.main_links[0].insert_link(self.empty_tabs.len(), Some(link));
            self.show_empty(None, w, cx);
        }
    }
}
