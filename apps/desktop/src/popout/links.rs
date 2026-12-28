use super::*;
use crate::navigation::FragmentJump;

pub(super) enum Origin {
    Reading(EntityId, std::sync::Weak<vault::ReadingSources>),
    Live(Arc<vault::LiveNotes>),
}

impl Origin {
    fn current(&self, p: &Popout, d: &Desk, h: AnyWindowHandle, from: &str, cx: &App) -> bool {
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
                if !d.workspace.live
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
    focus: FocusHandle,
}

impl Choice {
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
        beside: bool,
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
            Some(d.linked_command(&link, beside, click, cx))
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
                || !d.v.link_targets(&p.from, &p.link).contains(&p.from)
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
            let row = match crate::navigation::fragment_destination(&e.value(), &p.link, d.appearance.language)? {
                FragmentJump::Line(row) => row,
                FragmentJump::Choose(query) => {
                    let pending = block_choice::Pending::capture(d,h,p.source,query,cx)?;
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
            let (Cmd::Link(from, _) | Cmd::LinkBeside(from, _) | Cmd::WindowLink(from, _)) = &cmd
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
                let paths = d.v.link_targets(from, link);
                if paths.is_empty() || d.v.file_target(from, link).is_some() {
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
            let focus = cx.focus_handle();
            let multiple = paths.len() > 1;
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
                paths,
                selected: 0,
                focus: focus.clone(),
            });
            if multiple {
                focus.focus(w, cx);
                cx.notify();
            } else {
                self.choose_link(Some(0), w, cx);
            }
            return;
        }
        // Keep attachments, external URLs, new windows and creation on the main surface.
        let _ = self.owner.update(cx, |_, parent, cx| {
            let _ = self.desk.update(cx, |d, cx| d.action(cmd, parent, cx));
            parent.activate_window();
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
                    && d.v.link_targets(&p.from, &p.link) == p.paths)
            })
            .map_err(|_| "Workspace closed")??;
        let token = crate::mcp_session::digest_hex(&format!(
            "{:p}/{:?}/{}",
            Arc::as_ptr(&p.token),
            p.source,
            json!([p.from, p.link, p.paths, p.separate, p.selected, current])
        ));
        if name == "desktop_picker" {
            let offset = args["offset"].as_u64().unwrap_or(0) as usize;
            let limit = args["limit"].as_u64().unwrap_or(25) as usize;
            let mut rows = Vec::new();
            let mut bytes = 0;
            for (index, path) in p.paths.iter().enumerate().skip(offset).take(limit) {
                let row = json!({"index":index,"label":path,"available":current});
                bytes += row.to_string().len();
                if bytes > 65536 && !rows.is_empty() {
                    break;
                }
                rows.push(row);
            }
            let end = offset + rows.len();
            return Ok(
                json!({"token":token,"linkChoice":true,"selected":p.selected,
                "pending":false,"canCreate":false,"stale":!current,"query":"","rows":rows,
                "total":p.paths.len(),"nextOffset":(end<p.paths.len()).then_some(end)}),
            );
        }
        if args["token"] != token {
            return Err("Link choices changed. Inspect desktop_picker again");
        }
        match name {
            "desktop_dismiss" => self.choose_link(None, w, cx),
            "desktop_picker_select" | "desktop_choose" if current => {
                let index = args["index"].as_u64().ok_or("Missing index")? as usize;
                if index >= p.paths.len() {
                    return Err("Unknown link choice");
                }
                if name == "desktop_choose" {
                    self.choose_link(Some(index), w, cx);
                } else {
                    self.link_choice.as_mut().ok_or("Picker closed")?.selected = index;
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
        if let Some(i) = index
            && p.paths.len() > 1
            && let Ok(current) = self
                .desk
                .read_with(cx, |d, _| d.v.link_targets(&p.from, &p.link))
            && current != p.paths
            && !current.is_empty()
        {
            p.selected = p
                .paths
                .get(i)
                .and_then(|path| current.iter().position(|v| v == path))
                .unwrap_or(0);
            p.paths = current;
            p.token = Arc::new(());
            p.focus.focus(w, cx);
            self.link_choice = Some(p);
            self.format_error = Some("Список заметок изменился. Уточните выбор".into());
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
                            || d.v.link_targets(&p.from, &p.link) != p.paths
                        {
                            return Err("Ссылка или исходная вкладка изменилась".into());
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
                                let row = match crate::navigation::fragment_destination(&e.value(), &p.link, d.appearance.language)? {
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
                                let row = match crate::navigation::fragment_destination(&e.value(), &p.link, d.appearance.language)? {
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
                                view.selections = vec![(at, at, false)];
                                view.scroll_anchor = Some((at, 0));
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
        cx.stop_propagation();
        w.prevent_default();
        let last = p.paths.len() - 1;
        let i = p.selected;
        match e.keystroke.key.as_str() {
            "escape" => self.choose_link(None, w, cx),
            "enter" if !e.is_held => self.choose_link(Some(i), w, cx),
            "up" => p.selected = i.saturating_sub(1),
            "down" => p.selected = (i + 1).min(last),
            "pageup" => p.selected = i.saturating_sub(6),
            "pagedown" => p.selected = (i + 6).min(last),
            "home" => p.selected = 0,
            "end" => p.selected = last,
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn link_view(&self, d: &Desk, cx: &Context<Self>) -> Option<AnyElement> {
        let p = self.link_choice.as_ref()?;
        let start = p.selected / 6 * 6;
        let mut card = div()
            .flex()
            .flex_col()
            .p_3()
            .gap_1()
            .rounded_lg()
            .shadow_lg()
            .bg(d.panel())
            .w_full()
            .max_w(px(620.))
            .max_h(relative(0.95))
            .id("link-options")
            .overflow_y_scroll()
            .child(format!(
                "Выберите заметку · {} из {}",
                p.selected + 1,
                p.paths.len()
            ));
        for (i, path) in p.paths.iter().enumerate().skip(start).take(6) {
            let token = p.token.clone();
            card = card.child(
                div()
                    .id(("window-link", i))
                    .rounded_md()
                    .p_2()
                    .flex_none()
                    .cursor_pointer()
                    .when(i == p.selected, |row| row.bg(d.selected()))
                    .hover(|row| row.bg(d.selected()))
                    .child(path.clone())
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.link_choice.as_ref().is_some_and(|p| {
                            Arc::ptr_eq(&token, &p.token) && p.selected / 6 == start / 6
                        }) {
                            s.choose_link(Some(i), w, cx);
                        }
                    })),
            );
        }
        let mut footer = div()
            .flex()
            .gap_3()
            .text_sm()
            .child("↑ ↓  Выбор    Enter  Открыть");
        for (id, label, at) in [
            ("links-prev", "‹", start.checked_sub(1)),
            (
                "links-next",
                "›",
                (start + 6 < p.paths.len()).then_some(start + 6),
            ),
            ("links-close", "Отмена", None),
        ] {
            if at.is_none() && id != "links-close" {
                continue;
            }
            let token = p.token.clone();
            footer = footer.child(
                div()
                    .id(id)
                    .px_2()
                    .cursor_pointer()
                    .hover(|b| b.underline())
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if !s.link_choice.as_ref().is_some_and(|p| {
                            Arc::ptr_eq(&token, &p.token) && p.selected / 6 == start / 6
                        }) {
                            return;
                        }
                        if let Some(i) = at {
                            if let Some(p) = &mut s.link_choice {
                                p.selected = i;
                                cx.notify();
                            }
                        } else {
                            s.choose_link(None, w, cx);
                        }
                    })),
            );
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .track_focus(&p.focus)
                .bg(rgba(0x00000077))
                .flex()
                .items_center()
                .justify_center()
                .p_3()
                .child(card.child(footer))
                .into_any_element(),
        )
    }
}
