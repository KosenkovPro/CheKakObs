use super::palette::Target;
use super::*;
use crate::reopen::list::{Action, List, Row, forget};
pub(super) mod group;
use std::rc::Rc;

impl Desk {
    // Editors return to their existing tabs. Only blank slots and linked views
    // need a new owner when the OS window and its local history disappear.
    pub(super) fn archive_window_tabs(
        &mut self,
        h: AnyWindowHandle,
        history: Option<&Closed>,
        cx: &App,
    ) {
        if !self.has_window(h) {
            return;
        }
        let id = h.window_id();
        let mut entries = Vec::new();
        if let Some(history) = history {
            for entry in &history.stack {
                if entry.note.is_none() {
                    let place = reopen::Place::from_window(self, entry.visual, None, None);
                    entries.push(reopen::Closed::Blank(
                        entry.link.clone(),
                        place,
                        entry.quick.clone(),
                    ));
                }
            }
        }
        if let Some(blanks) = self.window_blanks.get(&id) {
            let row = self.window_rows.get(&id);
            let notes = self.window_tabs(h);
            let active = blanks.iter().position(|&b| b);
            // The active slot must be the first item reopened, even on a strip
            // longer than the history limit. Keep the others in visual order.
            let slots = active
                .into_iter()
                .chain((0..blanks.len()).filter(|&i| Some(i) != active))
                .take(reopen::HISTORY_LIMIT)
                .collect::<Vec<_>>();
            let mut planned = Vec::new();
            for i in slots {
                let visual = row.map_or(notes.len() + i, |r| {
                    r.slots.visual(notes.len() + i, notes.len(), 0)
                });
                let before = visual.saturating_sub(i);
                let mut place = reopen::Place::from_window(
                    self,
                    visual,
                    before
                        .checked_sub(1)
                        .and_then(|n| notes.get(n))
                        .map(|t| t.n.path.as_str()),
                    notes.get(before).map(|t| t.n.path.as_str()),
                );
                // Several slots can share a note boundary. Use the nearest
                // previously restored slot on either side to keep their order.
                for right in [false, true] {
                    if let Some((_, _, reopen::Closed::Blank(link, _, quick))) = planned
                        .iter()
                        .filter(|(index, rank, _)| *rank == before && (*index > i) == right)
                        .min_by_key(|(index, _, _)| i.abs_diff(*index))
                    {
                        place.beside_slot(link.as_ref().map(|l| l.visit_id), quick.as_ref(), right);
                    }
                }
                let link = row.and_then(|r| r.links.get(&i)).cloned();
                if let Some(l) = &link {
                    l.park(&self.v, &self.tabs, &self.linked_sources, cx);
                }
                let quick = link.is_none().then(|| {
                    row.and_then(|r| r.quick_tabs.get(&i))
                        .cloned()
                        .unwrap_or_default()
                });
                planned.push((i, before, reopen::Closed::Blank(link, place, quick)));
            }
            entries.extend(planned.into_iter().rev().map(|(_, _, entry)| entry));
        }
        for entry in entries {
            self.remember_closed(entry);
        }
    }

    pub(crate) fn relocate_window_history(
        &self,
        moves: &[(String, String)],
        cx: &mut Context<Self>,
    ) {
        if self.popouts.is_empty() {
            return;
        }
        for slot in self
            .window_rows
            .values()
            .flat_map(|row| row.quick_tabs.values())
        {
            let mut state = slot.borrow_mut();
            for (old, new) in moves {
                state.relocate(old, new);
            }
        }
        let moves = Rc::new(moves.to_vec());
        for h in self.popouts.iter().copied() {
            let moves = moves.clone();
            cx.defer(move |cx| {
                let _ = h.update(cx, |_, w, cx| {
                    if let Ok(p) = Root::read(w, cx).view().clone().downcast::<Popout>() {
                        p.update(cx, |s, cx| {
                            s.relocate_quick_input(&moves, w, cx);
                            for (old, new) in moves.iter() {
                                s.trail.relocate(old, new);
                                if let Some((_, view)) = &mut s.pending_reopen
                                    && view.as_ref().is_some_and(|v| {
                                        vault::relocated(&v.path, old, new).is_some()
                                    })
                                {
                                    *view = None;
                                }
                                for entry in &mut s.closed.stack {
                                    let entry = Rc::make_mut(entry);
                                    if let Some((_, view)) = &mut entry.note
                                        && let Some(path) = vault::relocated(&view.path, old, new)
                                    {
                                        view.path = path;
                                    }
                                    if let Some(slot) = &entry.quick {
                                        slot.borrow_mut().relocate(old, new);
                                    }
                                    if let Some(link) = &mut entry.link {
                                        linked::Linked::relocate_closed(link, old, new);
                                    }
                                }
                            }
                            cx.notify();
                        });
                    }
                });
            });
        }
    }
}

#[derive(Clone)]
struct Entry {
    quick: Option<tabs::QuickTab>,
    visual: usize,
    link: Option<Rc<linked::Linked>>,
    note: Option<(EntityId, vault::View)>,
}

#[derive(Clone, Default)]
pub(super) struct Closed {
    stack: Vec<Rc<Entry>>,
    epoch: u64,
}

impl Closed {
    pub(super) fn available(&self) -> bool {
        !self.stack.is_empty()
    }

    fn push(&mut self, entry: Entry) {
        if self.stack.len() >= reopen::HISTORY_LIMIT {
            self.stack.remove(0);
        }
        self.epoch += 1;
        self.stack.push(Rc::new(entry));
    }

    pub(super) fn blank(
        &mut self,
        visual: usize,
        link: Option<Rc<linked::Linked>>,
        quick: Option<tabs::QuickTab>,
    ) {
        self.push(Entry {
            quick,
            visual,
            link,
            note: None,
        });
    }
}

impl Popout {
    pub(super) fn pin_tab(&self, id: EntityId, w: &Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        let _ = self.desk.update(cx, |d, cx| {
            if d.move_progress.is_some() {
                return;
            }
            if let Some(t) = d
                .tabs
                .iter_mut()
                .find(|t| t.in_window(h) && t.e.entity_id() == id)
            {
                t.popout_pin = Some(!t.window_pinned());
                cx.notify();
            }
        });
    }

    pub(super) fn close_note_tab(&mut self, id: EntityId, w: &mut Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        let Ok(Some(entry)) = self.desk.read_with(cx, |d, cx| {
            if d.move_progress.is_some()
                || d.review.is_some()
                || self.blank.input.read(cx).is_composing()
            {
                return None;
            }
            let tabs = d.window_tabs(h);
            let i = tabs.iter().position(|t| t.e.entity_id() == id)?;
            let visual = d
                .window_rows
                .get(&h.window_id())
                .map_or(i, |row| row.slots.visual(i, tabs.len(), 0));
            let view = self.capture_note(d, tabs[i], cx)?;
            Some(Entry {
                quick: None,
                visual,
                link: None,
                note: Some((id, view)),
            })
        }) else {
            return;
        };
        if self.field_sheet.as_ref().is_some_and(|s| s.source.id == id)
            && !self.guard_field_close(cx)
        {
            return;
        }
        if self.release(true, false, Some(id), w, cx) {
            w.remove_window();
        } else if self
            .desk
            .read_with(cx, |d, _| {
                d.tabs
                    .iter()
                    .any(|t| t.e.entity_id() == id && t.popout.is_none())
            })
            .unwrap_or(false)
        {
            // release also returns false on save failure. Only record a completed return.
            self.closed.push(entry);
            self.readers.remove(&id);
            cx.notify();
        }
    }

    pub(super) fn reopen_local(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.reopen_index(0, false, w, cx)
    }
    fn reopen_index(&mut self, index: usize, chosen: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.closed.stack.len().checked_sub(index + 1) else {
            return;
        };
        let epoch = self.closed.epoch;
        let target = self
            .desk
            .read_with(cx, |d, _| Target::current(d, w.window_handle()))
            .ok()
            .flatten();
        let Some(entry) = self.closed.stack.get(slot).cloned() else {
            return;
        };
        let h = w.window_handle();
        let desk = self.desk.clone();
        let owner = self.owner;
        let weak = cx.weak_entity();
        // Assigning an editor focuses its destination through the window handle.
        // Leave the current window update before doing so.
        cx.defer(move |cx| {
            let _ = owner.update(cx, |_, main, cx| {
                let _ = desk.update(cx, |d, cx| {
                    let current = weak
                        .read_with(cx, |p, cx| {
                            p.closed.epoch == epoch
                                && p.closed
                                    .stack
                                    .get(slot)
                                    .is_some_and(|item| Rc::ptr_eq(item, &entry))
                                && !p.blank.input.read(cx).is_composing()
                                && p.blank.quick.is_none()
                                && p.palette.is_none()
                                && p.field_sheet.is_none()
                                && p.picture.is_none()
                                && p.link_choice.is_none()
                        })
                        .unwrap_or(false);
                    if !current
                        || (chosen && Target::current(d, h) != target)
                        || d.window_slides.contains_key(&h.window_id())
                        || !d.has_window(h)
                        || d.review.is_some()
                        || d.move_progress.is_some()
                        || d.window_tab(h).is_some_and(|t| t.e.read(cx).is_composing())
                    {
                        return;
                    }
                    let fail = |message: String, retry_later: bool, cx: &mut Context<Desk>| {
                        let _ = weak.update(cx, |p, cx| {
                            if retry_later && !chosen {
                                let failed = p.closed.stack.remove(slot);
                                p.closed.epoch += 1;
                                p.closed.stack.insert(0, failed);
                            }
                            p.format_error = Some(message);
                            cx.notify();
                        });
                    };
                    let count = d.window_tabs(h).len();
                    let blanks = d.window_blanks.get(&h.window_id()).map_or(0, Vec::len);
                    let Some((original, view)) = &entry.note else {
                        let link = match entry
                            .link
                            .as_ref()
                            .map(|link| d.reconnect_link(link, main, cx))
                            .transpose()
                        {
                            Ok(link) => link,
                            Err(message) => {
                                fail(message, true, cx);
                                return;
                            }
                        };
                        let i = d
                            .window_rows
                            .entry(h.window_id())
                            .or_default()
                            .slots
                            .insert_visual(entry.visual.min(count + blanks), count, 0, blanks);
                        let row = d.window_rows.entry(h.window_id()).or_default();
                        row.insert_link(i, link);
                        if let Some(q) = &entry.quick {
                            row.quick_tabs.insert(i, q.clone());
                        }
                        let list = d.window_blanks.entry(h.window_id()).or_default();
                        list.fill(false);
                        list.insert(i, true);
                        let _ = weak.update(cx, |p, cx| {
                            p.closed.stack.remove(slot);
                            p.closed.epoch += 1;
                            p.blank.active = None;
                            cx.notify();
                        });
                        cx.notify();
                        return;
                    };
                    let existing = d
                        .tabs
                        .iter()
                        .find(|t| t.e.entity_id() == *original)
                        .or_else(|| d.tabs.iter().find(|t| t.n.path == view.path));
                    if let Some(t) = existing {
                        if t.popout.is_some() {
                            fail("Заметка уже открыта в отдельном окне".into(), true, cx);
                            return;
                        }
                        if t.opening
                            || t.conflict.is_some()
                            || t.e.read(cx).is_composing()
                            || d.v.changed(&t.n.path, &t.n.rev)
                        {
                            fail(
                                "Дождитесь открытия, завершите ввод или разрешите конфликт".into(),
                                false,
                                cx,
                            );
                            return;
                        }
                    }
                    let new_writer = existing.is_none();
                    let main_position =
                        existing.map(|t| (t.capture(&t.e, cx), t.e.read(cx).text().clone()));
                    let path = existing.map_or_else(|| view.path.clone(), |t| t.n.path.clone());
                    if !d.v.contains_note(&path) {
                        fail(format!("Заметка недоступна · {path}"), true, cx);
                        return;
                    }
                    d.send_tree_notes(&[path.clone()].into(), &path, h, main, cx);
                    let Some(t) = d.window_tab(h).filter(|t| t.n.path == path) else {
                        fail(
                            format!("Не удалось вернуть вкладку · {}", d.status),
                            false,
                            cx,
                        );
                        return;
                    };
                    t.open_window_reader.set(false);
                    let editor = t.e.clone();
                    let id = editor.entity_id();
                    let exact = path == view.path
                        && d.v
                            .buffer_revision(&t.n, &editor.read(cx).value())
                            .ok()
                            .as_ref()
                            == Some(&view.revision);
                    let index = d
                        .window_rows
                        .entry(h.window_id())
                        .or_default()
                        .slots
                        .place_note(None, entry.visual, count, 0, blanks);
                    let before = d
                        .window_tabs(h)
                        .into_iter()
                        .filter(|t| t.e.entity_id() != id)
                        .nth(index)
                        .map(|t| t.e.entity_id());
                    d.reorder_window(h, id, before, cx);
                    if exact {
                        if let Some(t) = d.tabs.iter().find(|t| t.e == editor) {
                            t.live.queue_folds(view, editor.read(cx));
                        }
                        groups::restore_editor(&editor, view, cx);
                    }
                    if let Some(t) = d.tabs.iter_mut().find(|t| t.e == editor) {
                        if exact && id == *original {
                            t.main_position = main_position;
                        }
                        if new_writer {
                            t.live_override = view.live_override;
                            t.e.update(cx, |_, cx| cx.notify());
                        }
                        t.popout_pin = Some(view.pinned);
                    }
                    let _ = weak.update(cx, |p, cx| {
                        p.closed.stack.remove(slot);
                        p.closed.epoch += 1;
                        p.pending_reopen = Some((id, exact.then(|| view.clone())));
                        cx.notify();
                    });
                    cx.notify();
                });
            });
        });
    }

    pub(super) fn restore_reopened(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((id, view)) = self.pending_reopen.take() else {
            return;
        };
        if self.id != Some(id) || self.blank.active.is_some() {
            return;
        }
        let Some(view) = view else {
            self.format_error = Some("Заметка изменилась · прежняя позиция пропущена".into());
            return;
        };
        if view.reading == Some(true) {
            self.refresh_reader(w, cx);
            if let Some(r) = self.readers.get_mut(&id) {
                r.restore_visit(&view, r.cursor);
            }
        } else {
            self.readers.remove(&id);
        }
    }
}

impl Popout {
    fn closed_list(&self, id: EntityId, d: &Desk) -> List {
        let rows = self
            .closed
            .stack
            .iter()
            .rev()
            .map(|e| {
                if let Some((_, v)) = &e.note {
                    Row::note(v, e.visual, d.appearance.language)
                } else {
                    Row::blank(d, e.link.as_deref(), e.quick.as_ref(), e.visual)
                }
            })
            .collect();
        List::new(id, self.closed.epoch, rows, d)
    }

    pub(super) fn closed_button(&self, d: &Desk, cx: &Context<Self>) -> impl IntoElement {
        use gpui_component::{
            button::{Button, ButtonVariants},
            menu::DropdownMenu,
        };
        let weak = cx.weak_entity();
        let lang = d.appearance.language;
        let light = d.appearance.light;
        let title = lang.text("Недавно закрытые вкладки", "Recently closed tabs");
        Button::new("window-closed-tabs")
            .ghost()
            .compact()
            .w(px(28.))
            .child(d.glyph(Icon::Reopen, 16.))
            .tooltip(title)
            .accessibility_label(title)
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, w, cx| {
                let Some(window) = weak.upgrade() else {
                    return menu;
                };
                let p = window.read(cx);
                let Some(owner) = p.desk.upgrade() else {
                    return menu;
                };
                let list = p.closed_list(window.entity_id(), owner.read(cx));
                let weak = weak.clone();
                list.menu(menu, lang, light, w, cx, move |action, token, w, cx| {
                    let _ = weak.update(cx, |p, cx| {
                        let Some(owner) = p.desk.upgrade() else {
                            return;
                        };
                        let d = owner.read(cx);
                        if p.closed_list(cx.entity_id(), d).matches(token)
                            && !d.jump_busy(cx)
                            && !d.mcp_dialog_open()
                        {
                            match action {
                                Action::Preview(target) => {
                                    let _ = owner.update(cx, |d, cx| {
                                        d.preview_visit(target, Some(w.window_handle()), w, cx)
                                    });
                                    cx.notify();
                                }
                                Action::Restore(index) => {
                                    p.reopen_index(index, true, w, cx);
                                }
                                Action::Forget(index) => {
                                    forget(&mut p.closed.stack, &mut p.closed.epoch, index);
                                    cx.notify();
                                }
                                Action::Read(_) => unreachable!(),
                            }
                        } else {
                            p.format_error = Some(
                                "Список изменился или открыто другое окно. Повторите выбор".into(),
                            );
                            cx.notify();
                        }
                    });
                })
            })
    }

    pub(crate) fn mcp_close_view(
        &mut self,
        args: &serde_json::Value,
        views: &mut tab_search::Views,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use tab_search::WindowTab;
        let h = w.window_handle();
        let owner = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = owner.read(cx);
        if d.jump_busy(cx)
            || d.mcp_dialog_open()
            || cx.has_active_drag()
            || d.window_move_pending()
            || d.window_slides.contains_key(&h.window_id())
            || self.blank.input.read(cx).is_composing()
            || self.palette.is_some()
            || self.blank.quick.is_some()
            || self.field_sheet.is_some()
            || self.picture.is_some()
            || self.link_choice.is_some()
            || d.window_tabs(h).iter().any(|t| t.e.read(cx).is_composing())
            || d.window_rows.get(&h.window_id()).is_none_or(|r| {
                r.links
                    .values()
                    .any(|l| l.editor().is_some_and(|e| e.read(cx).is_composing()))
            })
        {
            return Err("Finish current operation first");
        }
        let target = views.close_window_target(d, args, h)?;
        match target {
            WindowTab::Editor(id) => {
                let t = d
                    .window_tabs(h)
                    .into_iter()
                    .find(|t| t.e.entity_id() == id)
                    .ok_or("Editor closed")?;
                if t.opening || t.conflict.is_some() {
                    return Err("Wait for loading or resolve the note conflict first");
                }
                self.close_note_tab(id, w, cx);
                if !owner
                    .read(cx)
                    .tabs
                    .iter()
                    .any(|t| t.e.entity_id() == id && t.popout.is_none())
                {
                    return Err("Note could not be returned to the main window");
                }
            }
            WindowTab::Blank(i) => {
                let count = d
                    .window_blanks
                    .get(&h.window_id())
                    .ok_or("Tab closed")?
                    .len();
                let identity = linked::SlotIdentity::detached(d, h, i);
                let epoch = self.closed.epoch;
                self.close_blank_at(Some((i, count, identity)), false, w, cx);
                if self.closed.epoch == epoch {
                    return Err("Tab could not be closed");
                }
            }
            WindowTab::File(_) => return Err("Choose an editor window tab"),
        }
        views.close_result(owner.read(cx))
    }

    pub(super) fn mcp_closed(
        &mut self,
        target: Target,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let h = w.window_handle();
        let owner = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = owner.read(cx);
        if Target::current(d, h) != Some(target) {
            return Err("Focus the window tab first");
        }
        match self.closed_list(cx.entity_id(), d).action(name, a)? {
            Action::Read(v) => Ok(v),
            Action::Preview(target) => {
                if d.window_slides.contains_key(&h.window_id())
                    || self.blank.input.read(cx).is_composing()
                    || self.palette.is_some()
                    || self.blank.quick.is_some()
                    || self.field_sheet.is_some()
                    || self.picture.is_some()
                    || self.link_choice.is_some()
                {
                    return Err("Finish current operation first");
                }
                let reply = owner.update(cx, |d, cx| d.preview_visit(target, Some(h), w, cx));
                cx.notify();
                reply
            }
            Action::Forget(index) => {
                if d.jump_busy(cx)
                    || d.mcp_dialog_open()
                    || cx.has_active_drag()
                    || d.window_slides.contains_key(&h.window_id())
                    || self.palette.is_some()
                {
                    return Err("Finish current operation first");
                }
                let removed = forget(&mut self.closed.stack, &mut self.closed.epoch, index);
                cx.notify();
                Ok(serde_json::json!({"removed":removed,"remaining":self.closed.stack.len()}))
            }
            Action::Restore(index) => {
                if d.jump_busy(cx)
                    || d.mcp_dialog_open()
                    || cx.has_active_drag()
                    || d.window_slides.contains_key(&h.window_id())
                    || self.blank.input.read(cx).is_composing()
                    || self.palette.is_some()
                    || self.blank.quick.is_some()
                    || self.field_sheet.is_some()
                    || self.picture.is_some()
                    || self.link_choice.is_some()
                {
                    return Err("Finish current operation first");
                }
                self.reopen_index(index, true, w, cx);
                Ok(serde_json::json!({"dispatched":true}))
            }
        }
    }
}
