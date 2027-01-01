use super::*;
use crate::navigation::FragmentJump;

pub(super) enum Origin {
    Reading(EntityId, std::sync::Weak<vault::ReadingSources>),
    Live(Arc<vault::LiveNotes>),
}

impl Origin {
    pub(super) fn current(
        &self,
        p: &Popout,
        d: &Desk,
        h: AnyWindowHandle,
        from: &str,
        cx: &App,
    ) -> bool {
        let Some(t) = d.window_tab(h) else {
            return false;
        };
        if p.blank.active.is_some()
            || p.id != Some(t.e.entity_id())
            || t.opening
            || t.e.read(cx).is_composing()
        {
            return false;
        }
        let sources = match self {
            Self::Reading(id, generation) => {
                let Some(r) = p.readers.get(id) else {
                    return false;
                };
                if *id != t.e.entity_id()
                    || !r.current_for(t, cx)
                    || !generation.ptr_eq(&Arc::downgrade(&r.sources))
                {
                    return false;
                }
                r.sources.as_ref()
            }
            Self::Live(page) => {
                if !d.note_live(t)
                    || p.readers.contains_key(&t.e.entity_id())
                    || !t.has_live_card(page, cx)
                {
                    return false;
                }
                &page.sources
            }
        };
        d.current_link_origin(&t.n.path, from, sources, cx)
    }
}

pub(super) struct Choice {
    token: Arc<()>,
    pub source: EntityId,
    pub linked: Option<u64>,
    pub(super) rail: Option<Arc<()>>,
    separate: bool,
    snapshot: Option<gpui_component::input::Rope>,
    from: String,
    origin: Option<Origin>,
    link: String,
    paths: Vec<String>,
    selected: usize,
    filtered: Vec<usize>,
    query: String,
    input: Option<(Entity<InputState>, Subscription)>,
    scroll: ScrollHandle,
    error: String,
}

impl Choice {
    fn filter(&mut self, query: String) {
        self.filtered = picker::link_choices::paths(&self.paths, &query)
            .map(|(i, _)| i)
            .collect();
        self.query = query;
        self.selected = 0;
        self.scroll = ScrollHandle::new();
        self.error.clear();
        self.token = Arc::new(());
    }

    fn highlight(&mut self, index: usize) {
        if index < self.filtered.len() {
            self.selected = index;
            self.scroll.scroll_to_item(index);
        }
    }

    fn viewport(&self) -> hotkeys::PickerViewport<'_> {
        hotkeys::PickerViewport::new(&self.scroll, self.filtered.len(), self.selected)
    }

    fn busy(&self, cx: &App) -> bool {
        let Some((field, _)) = &self.input else {
            return false;
        };
        let input = field.read(cx);
        input.is_composing() || input.value().as_ref() != self.query
    }

    pub(super) fn valid(&self, d: &Desk, h: AnyWindowHandle, cx: &App) -> bool {
        if let Some(token) = &self.rail {
            return d
                .rail_source(h, token, cx)
                .is_some_and(|t| t.e.entity_id() == self.source && t.n.path == self.from);
        }
        let active = d
            .window_blanks
            .get(&h.window_id())
            .and_then(|b| b.iter().position(|&v| v));
        if let Some(serial) = self.linked {
            return active.and_then(|i| d.linked_tab(h, i)).is_some_and(|l| {
                l.visit_id == serial
                    && l.source == self.source
                    && d.linked_input(&l, cx).is_ok_and(|(path, e)| {
                        path == self.from && self.snapshot.as_ref() == Some(e.read(cx).text())
                    })
            });
        }
        active.is_none()
            && d.window_tab(h).is_some_and(|t| {
                t.e.entity_id() == self.source
                    && (self.origin.is_some() || t.n.path == self.from)
                    && !t.opening
                    && !t.e.read(cx).is_composing()
            })
    }
}

impl Popout {
    pub(super) fn follow_mirror(
        &mut self,
        mode: crate::navigation::LinkOpen,
        click: Option<(usize, Modifiers, Point<Pixels>)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let Some(i) = self.blank.active else { return };
        let Ok(Some(result)) = self.desk.read_with(cx, |d, cx| {
            if d.review.is_some()
                || d.move_progress.is_some()
                || !d.window_blanks.get(&h.window_id())?.get(i).copied()?
            {
                return None;
            }
            let link = d.linked_tab(h, i)?;
            Some(d.linked_command(&link, mode, click, cx))
        }) else {
            return;
        };
        match result {
            Ok(cmd) => self.route_link(cmd, w, cx),
            Err(message) => {
                self.format_error = Some(message);
                cx.notify();
            }
        }
    }

    fn mirror_fragment(&mut self, p: &Choice, w: &mut Window, cx: &mut Context<Self>) {
        enum Destination {
            Choose(block_choice::Pending),
            Select(Entity<EditorState>, std::ops::Range<usize>),
        }
        let h = w.window_handle();
        let result = self.desk.read_with(cx, |d, cx| -> vault::Result<_> {
            if d.review.is_some()
                || d.move_progress.is_some()
                || !p.valid(d, h, cx)
                || !d.v.navigation_paths(&p.from, &p.link).contains(&p.from)
            {
                return Err("Исходная вкладка или ссылка изменилась".into());
            }
            let editor = self
                .blank
                .active
                .and_then(|i| d.linked_tab(h, i))
                .and_then(|l| l.editor())
                .ok_or("Вкладка закрыта")?;
            let e = editor.read(cx);
            let row = match crate::navigation::fragment_destination(
                &e.value(),
                &p.link,
                d.appearance.language,
            )? {
                FragmentJump::Line(row) => row,
                FragmentJump::Choose(query) => {
                    let pending = block_choice::Pending::capture(d, h, p.source, query, cx)?;
                    return Ok(Destination::Choose(pending));
                }
            };
            let lf = ropey::LineType::LF;
            if row as usize > e.text().byte_to_line_idx(e.text().len(), lf) {
                return Err("Позиция недоступна".into());
            }
            let at = e.text().line_to_byte_idx(row as usize, lf);
            Ok(Destination::Select(editor, at..at))
        });
        match result {
            Ok(Ok(Destination::Choose(pending))) => self.block_choice = Some(pending),
            Ok(Ok(Destination::Select(editor, range))) => {
                if editor.read(cx).selections() != [(range.clone(), false)] {
                    self.remember_current(w, cx);
                }
                editor.update(cx, |e, cx| {
                    groups::reveal_selection(e, &range, cx);
                    e.set_selected_range(range, cx);
                    e.focus(w, cx);
                });
                self.format_error = None;
            }
            Ok(Err(message)) => self.format_error = Some(message),
            Err(_) => return,
        }
        cx.notify();
    }

    pub(super) fn route_link(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        if let Cmd::SearchTag(name, toggle) = cmd {
            self.search_tag(&name, toggle, w, cx);
            return;
        }
        self.route_embedded_link(cmd, None, w, cx)
    }
    pub(super) fn route_embedded_link(
        &mut self,
        cmd: Cmd,
        card: Option<Arc<vault::LiveNotes>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.route_from(cmd, card.map(Origin::Live), None, w, cx)
    }
    pub(super) fn route_from(
        &mut self,
        cmd: Cmd,
        origin: Option<Origin>,
        rail: Option<Arc<()>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        // Reject stale clicks before fallback routing, including URLs and files.
        if let Some(origin) = &origin {
            let (Cmd::Link(from, _)
            | Cmd::SplitLink(from, _, _)
            | Cmd::LinkBeside(from, _)
            | Cmd::WindowLink(from, _)) = &cmd
            else {
                return;
            };
            if !self
                .desk
                .read_with(cx, |d, cx| origin.current(self, d, h, from, cx))
                .unwrap_or(false)
            {
                self.format_error = Some("Источник ссылки изменился. Обновите просмотр".into());
                cx.notify();
                return;
            }
        }
        if let Cmd::Link(from, link) | Cmd::LinkBeside(from, link) = &cmd
            && !vault::launch::is_uri(link)
            && vault::web::address(link).is_err()
            && let Ok(Some((source, linked, snapshot, paths))) = self.desk.read_with(cx, |d, cx| {
                let mirror = self.blank.active.and_then(|i| d.linked_tab(h, i));
                let t = if let Some(token) = &rail {
                    d.rail_source(h, token, cx)?
                } else if let Some(l) = &mirror {
                    if origin.is_some() || d.linked_input(l, cx).is_err() {
                        return None;
                    }
                    d.link_source(l.source)?
                } else {
                    d.window_tab(h)?
                };
                if (origin.is_none() && t.n.path != *from) || t.e.read(cx).is_composing() {
                    return None;
                }
                // Match main-window priority when e.g. map.pdf and map.pdf.md coexist.
                let paths = d.v.navigation_paths(from, link);
                if paths.is_empty() || (paths.len() == 1 && !d.v.contains_note(&paths[0])) {
                    return None;
                }
                Some((
                    t.e.entity_id(),
                    mirror.as_ref().map(|l| l.visit_id),
                    mirror.map(|_| t.e.read(cx).text().clone()),
                    paths,
                ))
            })
        {
            self.clear_preview(w, cx);
            // A unique target is dispatched immediately and never needs a text field.
            let input = (paths.len() > 1).then(|| {
                let lang = self
                    .desk
                    .read_with(cx, |d, _| d.appearance.language)
                    .unwrap_or_default();
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder(lang.text("Уточните путь к файлу", "Specify the file path"))
                });
                let change = cx.subscribe(
                    &input,
                    |s, field, event: &gpui_component::input::InputEvent, cx| {
                        if matches!(event, gpui_component::input::InputEvent::Change)
                            && let Some(p) = s.link_choice.as_mut()
                            && p.input.as_ref().is_some_and(|(input, _)| *input == field)
                            && field.read(cx).value().as_ref() != p.query
                        {
                            p.filter(field.read(cx).value().to_string());
                            cx.notify();
                        }
                    },
                );
                (input, change)
            });
            let focus = input.as_ref().map(|(field, _)| field.clone());
            self.link_choice = Some(Choice {
                token: Arc::new(()),
                source,
                linked,
                rail,
                snapshot,
                separate: matches!(cmd, Cmd::LinkBeside(..)),
                from: from.clone(),
                origin,
                link: link.clone(),
                filtered: (0..paths.len()).collect(),
                paths,
                selected: 0,
                input,
                scroll: ScrollHandle::new(),
                query: String::new(),
                error: String::new(),
            });
            if let Some(input) = focus {
                input.update(cx, |field, cx| field.focus(w, cx));
                cx.notify();
            } else {
                self.choose_link(Some(0), w, cx);
            }
            return;
        }
        // Keep attachments, external URLs, new windows and creation on the main surface.
        let _ = self.owner.update(cx, |_, parent, cx| {
            // Activate the owner before routing. The action may focus an
            // existing detached viewer, which must keep that focus.
            parent.activate_window();
            let _ = self.desk.update(cx, |d, cx| d.action(cmd, parent, cx));
        });
    }

    pub(super) fn mcp_link_choice(
        &mut self,
        target: palette::Target,
        name: &str,
        args: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use serde_json::json;
        let h = w.window_handle();
        let p = self.link_choice.as_ref().ok_or("Link picker closed")?;
        let current = self
            .desk
            .read_with(cx, |d, cx| {
                if palette::Target::current(d, h) != Some(target) {
                    return Err("Focus the requested tab first");
                }
                Ok(!d.mcp_dialog_open()
                    && p.valid(d, h, cx)
                    && p.origin
                        .as_ref()
                        .is_none_or(|o| o.current(self, d, h, &p.from, cx))
                    && d.v.navigation_paths(&p.from, &p.link) == p.paths)
            })
            .map_err(|_| "Workspace closed")??;
        let (input, _) = p.input.as_ref().ok_or("Picker closed")?;
        let busy = p.busy(cx);
        let token = crate::mcp_session::digest_hex(&format!(
            "{:p}/{:?}/{:?}/{}",
            Arc::as_ptr(&p.token),
            input.entity_id(),
            p.source,
            json!([
                p.from, p.link, p.paths, p.separate, p.selected, current, p.query
            ])
        ));
        if name == "desktop_picker" {
            return self
                .desk
                .read_with(cx, |d, _| {
                    picker::link_choices::Page {
                        token: &token,
                        query: &p.query,
                        viewport: p.viewport(),
                        busy,
                        stale: !current,
                        error: &p.error,
                    }
                    .read(
                        args,
                        &d.v,
                        p.filtered.iter().map(|&i| p.paths[i].as_str()),
                    )
                })
                .map_err(|_| "Workspace closed")?;
        }
        if args["token"] != token || busy {
            return Err("Link choices busy or changed. Inspect desktop_picker again");
        }
        match name {
            "desktop_dismiss" => self.choose_link(None, w, cx),
            "desktop_filter" if current => {
                let query = args["query"].as_str().ok_or("Missing query")?;
                if query.chars().any(char::is_control) {
                    return Err("Use a single line");
                }
                input
                    .clone()
                    .update(cx, |field, cx| field.set_value(query.to_owned(), w, cx));
                self.link_choice
                    .as_mut()
                    .ok_or("Picker closed")?
                    .filter(query.to_owned());
                cx.notify();
            }
            "desktop_picker_scroll" if current && !cx.has_active_drag() => {
                let y = p.viewport().scroll_to(&args["scrollY"])?;
                cx.notify();
                return Ok(json!({"dispatched":true,"scrollY":y}));
            }
            "desktop_picker_select" | "desktop_choose" if current => {
                let index = p.viewport().select(args, true)?;
                if name == "desktop_choose" {
                    self.choose_link(Some(index), w, cx);
                } else {
                    self.link_choice
                        .as_mut()
                        .ok_or("Picker closed")?
                        .highlight(index);
                    cx.notify();
                }
            }
            _ => return Err("Unavailable link choice. Dismiss and reopen if stale"),
        }
        Ok(json!({"dispatched":true}))
    }

    fn choose_link(&mut self, index: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(mut p) = self.link_choice.take() else {
            return;
        };
        let h = w.window_handle();
        let index = if let Some(i) = index {
            let Some(&actual) = p.filtered.get(i).filter(|_| !p.busy(cx)) else {
                self.link_choice = Some(p);
                return;
            };
            Some(actual)
        } else {
            None
        };
        if let Some(i) = index
            && let Some(input) = p.input.as_ref().map(|(field, _)| field.clone())
            && let Ok((current, lang)) = self.desk.read_with(cx, |d, _| {
                (
                    d.v.navigation_paths(&p.from, &p.link),
                    d.appearance.language,
                )
            })
            && current != p.paths
        {
            let old = p.paths[i].clone();
            p.paths = current;
            p.filter(p.query.clone());
            if let Some(row) = p.filtered.iter().position(|&i| p.paths[i] == old) {
                p.highlight(row);
            }
            p.error = lang
                .text(
                    "Список файлов изменился. Уточните выбор",
                    "File list changed. Check your choice.",
                )
                .into();
            input.update(cx, |field, cx| field.focus(w, cx));
            self.link_choice = Some(p);
            cx.notify();
            return;
        }
        if p.linked.is_some() {
            self.link_focus = None;
        } else {
            self.resume_editor = true;
        }
        cx.notify();
        let Some(path) = index.and_then(|i| p.paths.get(i)).cloned() else {
            return;
        };
        if !p.separate
            && p.rail.is_none()
            && p.linked.is_some()
            && path == p.from
            && p.link.split('|').next().is_some_and(|l| l.contains('#'))
        {
            self.mirror_fragment(&p, w, cx);
            return;
        }
        let owner = self.owner;
        let desk = self.desk.clone();
        let weak = cx.weak_entity();
        // Window selection itself updates the destination. Wait for the current
        // window's event handler to return before trying to focus it again.
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |d, cx| {
                    let result = (|| -> vault::Result<()> {
                        if !d.has_window(h)
                            || d.review.is_some()
                            || d.move_progress.is_some()
                            || !p.valid(d, h, cx)
                            || p.origin.as_ref().is_some_and(|origin| {
                                !weak
                                    .read_with(cx, |window, cx| {
                                        origin.current(window, d, h, &p.from, cx)
                                    })
                                    .unwrap_or(false)
                            })
                            || d.v.navigation_paths(&p.from, &p.link) != p.paths
                        {
                            return Err("Ссылка или исходная вкладка изменилась".into());
                        }
                        if !d.v.contains_note(&path) {
                            let (address, _) = d.v.selected_file_link(&p.from, &p.link, &path)?;
                            let command = if p.separate {
                                Cmd::LinkBeside(p.from.clone(), address)
                            } else {
                                Cmd::Link(p.from.clone(), address)
                            };
                            main.activate_window();
                            d.action(command, main, cx);
                            return Ok(());
                        }
                        if (p.rail.is_some()
                            || (p.origin.is_some()
                                && d.window_tab(h).is_some_and(|root| root.n.path != p.from)))
                            && let Some(t) = d
                                .tabs
                                .iter()
                                .chain(d.linked_sources.values())
                                .find(|t| t.n.path == path)
                        {
                            if t.conflict.is_some()
                                || t.opening
                                || t.e.read(cx).is_composing()
                                || d.v.changed(&path, &t.n.rev)
                            {
                                return Err(format!("Заметка изменена или недоступна · {path}"));
                            }
                            let hit = if p.link.split('|').next().is_some_and(|s| s.contains('#')) {
                                let e = t.e.read(cx);
                                let row = match crate::navigation::fragment_destination(
                                    &e.value(),
                                    &p.link,
                                    d.appearance.language,
                                )? {
                                    FragmentJump::Line(row) => row,
                                    FragmentJump::Choose(query) => {
                                        let id = t.e.entity_id();
                                        d.window_match(h, id, None, p.separate, cx)?;
                                        return d.queue_block_choice(h, id, query, cx);
                                    }
                                };
                                let at =
                                    e.text().line_to_byte_idx(row as usize, ropey::LineType::LF);
                                Some((row, at..at))
                            } else {
                                None
                            };
                            return d.window_match(h, t.e.entity_id(), hit, p.separate, cx);
                        }
                        if p.separate
                            && let Some(t) = d
                                .tabs
                                .iter()
                                .chain(d.linked_sources.values())
                                .find(|t| t.n.path == path)
                        {
                            if t.conflict.is_some() || d.v.changed(&t.n.path, &t.n.rev) {
                                return Err(format!("Заметка изменена или недоступна · {path}"));
                            }
                            let mut view = d
                                .duplicate_view(t.e.entity_id(), None, cx)
                                .ok_or("Дождитесь открытия заметки и завершите ввод")?;
                            if p.link.split('|').next().is_some_and(|s| s.contains('#')) {
                                let e = t.e.read(cx);
                                let row = match crate::navigation::fragment_destination(
                                    &e.value(),
                                    &p.link,
                                    d.appearance.language,
                                )? {
                                    FragmentJump::Line(row) => row,
                                    FragmentJump::Choose(query) => {
                                        let id = t.e.entity_id();
                                        d.window_match(h, id, None, true, cx)?;
                                        return d.queue_block_choice(h, id, query, cx);
                                    }
                                };
                                let lf = ropey::LineType::LF;
                                if row as usize > e.text().byte_to_line_idx(e.text().len(), lf) {
                                    return Err("Позиция недоступна".into());
                                }
                                let at = e.text().line_to_byte_idx(row as usize, lf);
                                view.table_anchor_right = None;
                                view.selections = vec![(at, at, false)];
                                view.set_text_anchor(Some((at, 0)));
                                view.scroll = (0, 0);
                            }
                            let link = d
                                .restore_mirrors([(0, vault::Visit::At(Box::new(view)))].into(), 1)
                                .remove(&0)
                                .ok_or("Исходная вкладка закрыта")?;
                            weak.update(cx, |window, cx| window.remember_origin(d, h, cx))
                                .map_err(|_| "Окно закрыто")?;
                            d.append_linked_tab(h, link, cx);
                            return Ok(());
                        }
                        let existing = d
                            .tabs
                            .iter()
                            .find(|t| t.n.path == path)
                            .and_then(|t| t.popout);
                        let target = existing.unwrap_or(h);
                        if existing.is_none() {
                            d.send_tree_notes(&[path.clone()].into(), &path, h, main, cx);
                        }
                        let t = d
                            .tabs
                            .iter()
                            .find(|t| t.in_window(target) && t.n.path == path)
                            .ok_or(
                                "Не удалось открыть заметку. Проверьте конфликты в главном окне",
                            )?;
                        let id = t.e.entity_id();
                        if p.link.split('|').next().is_some_and(|s| s.contains('#')) {
                            d.window_fragment(target, id, &p.link, cx)?;
                        } else if existing.is_some() {
                            d.select_window(target, id, cx);
                        }
                        Ok(())
                    })();
                    let _ = weak.update(cx, |s, cx| {
                        s.format_error = result.err();
                        cx.notify();
                    });
                    cx.notify();
                });
            });
        });
    }

    pub(super) fn link_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.link_choice.as_mut() else {
            return;
        };
        if p.busy(cx) {
            return;
        }
        let key = e.keystroke.key.as_str();
        match key {
            "escape" => self.choose_link(None, w, cx),
            "enter" => {
                if !e.is_held && !p.filtered.is_empty() {
                    let i = p.selected;
                    self.choose_link(Some(i), w, cx);
                }
            }
            "up" | "down" | "pageup" | "pagedown" => {
                let direction = match key {
                    "pageup" => "pageUp",
                    "pagedown" => "pageDown",
                    _ => key,
                };
                if let Ok(index) = p.viewport().destination(direction) {
                    p.highlight(index);
                }
            }
            "home" | "end" if p.query.is_empty() => {
                p.highlight(if key == "home" {
                    0
                } else {
                    p.filtered.len().saturating_sub(1)
                });
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
    }

    pub(super) fn link_view(&self, d: &Desk, cx: &Context<Self>) -> Option<AnyElement> {
        let p = self.link_choice.as_ref()?;
        let lang = d.appearance.language;
        let mut list = div()
            .id("link-options")
            .min_h_0()
            .max_h(px(350.))
            .overflow_y_scroll()
            .track_scroll(&p.scroll);
        if p.filtered.is_empty() {
            list = list.child(
                div()
                    .p_3()
                    .child(lang.text("Ничего не найдено", "No results found")),
            );
        }
        for (i, &source) in p.filtered.iter().enumerate() {
            let path = &p.paths[source];
            let hint = path.clone();
            let token = p.token.clone();
            let hover = d.selected();
            list = list.child(
                div()
                    .id(("window-link", i))
                    .role(Role::Button)
                    .aria_label(path.clone())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    })
                    .rounded_md()
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .when(i == p.selected, |row| row.bg(hover))
                    .hover(move |row| row.bg(hover))
                    .child(div().truncate().child(picker::link_choices::title(
                        path,
                        &p.query,
                        d.appearance.light,
                    )))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.link_choice
                            .as_ref()
                            .is_some_and(|p| Arc::ptr_eq(&token, &p.token) && !p.busy(cx))
                        {
                            s.choose_link(Some(i), w, cx);
                        }
                    })),
            );
        }
        let card = div()
            .flex()
            .flex_col()
            .p_3()
            .gap_2()
            .rounded_lg()
            .shadow_lg()
            .bg(d.panel())
            .border_1()
            .border_color(d.selected())
            .w(px(620.))
            .max_w(relative(0.93))
            .max_h_full()
            .min_h_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .text_color(d.accent())
                    .child(div().min_w_0().truncate().child(lang.text(
                        "НЕСКОЛЬКО ФАЙЛОВ С ЭТИМ ИМЕНЕМ",
                        "MULTIPLE FILES WITH THIS NAME",
                    )))
                    .child(hotkeys::palette_position(d, p.selected, p.filtered.len())),
            )
            .child(Input::new(&p.input.as_ref()?.0))
            .when(!p.error.is_empty(), |card| {
                card.child(div().text_color(rgb(0xdf647b)).child(p.error.clone()))
            })
            .child(list)
            .child(
                div()
                    .text_xs()
                    .text_color(d.accent())
                    .pt_2()
                    .border_t_1()
                    .border_color(d.selected())
                    .child(lang.text(
                        "↑ ↓  Выбор      Enter  Открыть      Esc  Отмена",
                        "↑ ↓  Select      Enter  Open      Esc  Cancel",
                    )),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x08071066))
                .flex()
                .justify_center()
                .items_start()
                .pt(px(65.))
                .pb_4()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, w, cx| {
                        cx.stop_propagation();
                        s.choose_link(None, w, cx);
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }
}
