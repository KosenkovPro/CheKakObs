use super::palette::Target;
use super::*;
use crate::navigation::{forget, trail};
use std::rc::Rc;

#[derive(Clone)]
struct Stop {
    editor: EntityId,
    linked: Option<u64>,
    view: vault::View,
}

#[derive(Default)]
pub(super) struct Trail {
    back: Vec<Rc<Stop>>,
    forward: Vec<Rc<Stop>>,
}

impl Desk {
    pub(crate) fn remember_heading_jump(
        &mut self,
        id: EntityId,
        at: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handle = w.window_handle();
        if let Some(t) = self.window_tab(handle).filter(|t| t.e.entity_id() == id) {
            let state = t.e.read(cx);
            if state.selections() == [(at..at, false)] {
                return;
            }
            let mut view = t.capture(&t.e, cx);
            view.pinned = t.window_pinned();
            view.reading = Some(false);
            view.reading_anchor = None;
            view.reading_y = 0;
            let Ok(revision) = self.v.buffer_revision(&t.n, &state.value()) else {
                return;
            };
            view.revision = revision;
            // A palette command may still hold this Popout. Only enqueue the
            // captured position once the original dispatch has released it.
            w.defer(cx, move |w, cx| {
                let Ok(pop) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
                    return;
                };
                pop.update(cx, |p, cx| {
                    if p.id == Some(id) && p.blank.active.is_none() {
                        p.trail.push(Stop {
                            editor: id,
                            linked: None,
                            view,
                        });
                        cx.notify();
                    }
                });
            });
        } else if let Some(t) = self
            .tabs
            .get(self.active)
            .filter(|t| t.e.entity_id() == id && t.popout.is_none())
        {
            let row =
                t.e.read(cx)
                    .text()
                    .byte_to_line_idx(at, ropey::LineType::LF);
            self.remember_jump(row as u32, false, cx);
        }
    }
}

/// Capture the selected mirror or writer in this window. Release the popout
/// borrow before GPUI handles focus changes, and commit only successful moves.
pub(crate) fn editor_jump(
    d: &Desk,
    editor: &Entity<EditorState>,
    w: &mut Window,
    cx: &mut App,
    apply: impl FnOnce(&mut Window, &mut App) -> chekakobs_mcp::Reply,
) -> chekakobs_mcp::Reply {
    let pop = Root::read(w, cx)
        .view()
        .clone()
        .downcast::<Popout>()
        .map_err(|_| "Editor window closed")?;
    let origin = pop.read(cx).position(d, w.window_handle(), cx);
    let mut reply = apply(w, cx)?;
    reply["historyRecorded"] = serde_json::json!(false);
    if let Some(old) = origin {
        let moved = crate::mcp_editor::jump_changed(&old.view, editor, cx);
        if moved {
            pop.update(cx, |p, cx| {
                p.trail.push(old);
                cx.notify();
            });
        }
        reply["historyRecorded"] = serde_json::json!(moved);
    }
    Ok(reply)
}

pub(crate) fn snapshot_navigation(
    h: AnyWindowHandle,
    d: &Desk,
    cx: &mut App,
) -> Option<vault::WindowNavigation> {
    h.update(cx, |_, w, cx| {
        let view = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
        let trail = &view.read(cx).trail;
        let save = |stop: &Rc<Stop>| {
            let tab = d.link_source(stop.editor)?;
            if tab.n.path != stop.view.path {
                return None;
            }
            let view = Box::new(stop.view.clone());
            match stop.linked {
                None if tab.popout == Some(h) => Some(vault::Visit::At(view)),
                Some(linked)
                    if d.window_rows
                        .get(&h.window_id())?
                        .links
                        .values()
                        .any(|l| l.source == stop.editor && l.visit_id == linked) =>
                {
                    Some(vault::Visit::Linked { linked, view })
                }
                _ => None,
            }
        };
        let history = vault::WindowNavigation {
            back: trail.back.iter().filter_map(save).collect(),
            forward: trail.forward.iter().filter_map(save).collect(),
        };
        (!history.is_empty()).then_some(history)
    })
    .ok()
    .flatten()
}

impl Trail {
    pub(super) fn restore(
        history: vault::WindowNavigation,
        d: &Desk,
        requested: &std::collections::HashSet<EntityId>,
        links: &std::collections::BTreeMap<usize, Rc<linked::Linked>>,
    ) -> Self {
        // Only rebind to the editors already selected for this window. Travel
        // still checks the buffer revision before restoring a position.
        let bind = |visit| {
            let (editor, linked, view) = match visit {
                vault::Visit::At(view) => {
                    let tab = d
                        .tabs
                        .iter()
                        .find(|t| requested.contains(&t.e.entity_id()) && t.n.path == view.path)?;
                    (tab.e.entity_id(), None, view)
                }
                vault::Visit::Linked { linked, view } => {
                    let link = links
                        .values()
                        .find(|l| l.visit_id == linked && l.path(d) == view.path)?;
                    (link.source, Some(linked), view)
                }
                vault::Visit::Path(_) => return None,
            };
            Some(Rc::new(Stop {
                editor,
                linked,
                view: *view,
            }))
        };
        Self {
            back: history.back.into_iter().filter_map(bind).collect(),
            forward: history.forward.into_iter().filter_map(bind).collect(),
        }
    }

    pub(super) fn relocate(&mut self, old: &str, new: &str) {
        for stop in self.back.iter_mut().chain(&mut self.forward) {
            if let Some(path) = vault::relocated(&stop.view.path, old, new) {
                Rc::make_mut(stop).view.path = path;
            }
        }
    }
    fn stack(&self, back: bool) -> &[Rc<Stop>] {
        if back { &self.back } else { &self.forward }
    }
    fn forget(&mut self, back: bool, action: forget::Forget) -> chekakobs_mcp::Reply {
        action.apply(if back {
            &mut self.back
        } else {
            &mut self.forward
        })
    }
    pub(super) fn available(&self, back: bool) -> bool {
        !self.stack(back).is_empty()
    }
    pub(super) fn retain(&mut self, ids: &[EntityId], row: Option<&tabs::WindowRow>) {
        // A tab returned to the main window is no longer ours to activate.
        for stack in [&mut self.back, &mut self.forward] {
            stack.retain(|stop| match stop.linked {
                None => ids.contains(&stop.editor),
                Some(serial) => row.is_some_and(|row| {
                    row.links
                        .values()
                        .any(|l| l.visit_id == serial && l.source == stop.editor)
                }),
            });
        }
    }
    fn push(&mut self, stop: Stop) {
        if !self.back.last().is_some_and(|s| {
            s.editor == stop.editor && s.linked == stop.linked && s.view == stop.view
        }) {
            self.back.push(Rc::new(stop));
            if self.back.len() > vault::WindowNavigation::MAX {
                self.back.remove(0);
            }
        }
        self.forward.clear();
    }
    fn commit(&mut self, back: bool, distance: usize, origin: Stop) {
        let (from, to) = if back {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        };
        let _ = trail::transfer(from, to, distance, Some(Rc::new(origin)));
    }
}

impl Popout {
    fn position(&self, d: &Desk, h: AnyWindowHandle, cx: &App) -> Option<Stop> {
        if let Some(i) = self.blank.active {
            let link = d.linked_tab(h, i)?;
            if !d.window_blanks.get(&h.window_id())?.get(i).copied()? {
                return None;
            }
            let mut view = d.duplicate_view(link.source, Some(&link), cx)?;
            view.pinned = link.pinned.get();
            return Some(Stop {
                editor: link.source,
                linked: Some(link.visit_id),
                view,
            });
        }
        let t = d.window_tab(h)?;
        let id = t.e.entity_id();
        let e = t.e.read(cx);
        if self.id != Some(id) || self.blank.active.is_some() || t.opening || e.is_composing() {
            return None;
        }
        Some(Stop {
            editor: id,
            linked: None,
            view: self.capture_note(d, t, cx)?,
        })
    }

    pub(super) fn capture_note(&self, d: &Desk, t: &Tab, cx: &App) -> Option<vault::View> {
        let id = t.e.entity_id();
        let e = t.e.read(cx);
        if t.opening || e.is_composing() {
            return None;
        }
        let reader = self.readers.get(&id);
        let mut view = t.capture(&t.e, cx);
        view.pinned = t.window_pinned();
        view.reading = Some(reader.is_some());
        view.reading_folds = reader.and_then(|r| r.scroll.saved_folds());
        view.reading_anchor = reader.and_then(|r| r.scroll.capture(e.text()));
        view.reading_y = reader.map_or(0, |r| f32::from(r.scroll.offset().y).round() as i32);
        view.revision = d.v.buffer_revision(&t.n, &e.value()).ok()?;
        Some(view)
    }

    pub(super) fn run_linked_command(
        &mut self,
        d: &Desk,
        jump: bool,
        w: &mut Window,
        cx: &mut App,
        run: impl FnOnce(&mut Window, &mut App) -> vault::Result<String>,
    ) -> vault::Result<String> {
        let origin = jump
            .then(|| self.position(d, w.window_handle(), cx))
            .flatten();
        let message = run(w, cx)?;
        if let Some(old) = origin {
            self.trail.push(old);
        }
        Ok(message)
    }

    pub(super) fn remember_origin(&mut self, d: &Desk, h: AnyWindowHandle, cx: &App) {
        if let Some(origin) = self.position(d, h, cx) {
            self.trail.push(origin);
        }
    }

    pub(super) fn remember_current(&mut self, w: &Window, cx: &App) {
        if let Ok(Some(stop)) = self
            .desk
            .read_with(cx, |d, cx| self.position(d, w.window_handle(), cx))
        {
            self.trail.push(stop);
        }
    }

    pub(super) fn remember_destination(
        &mut self,
        d: &Desk,
        h: AnyWindowHandle,
        id: EntityId,
        hit: Option<&std::ops::Range<usize>>,
        edit: bool,
        cx: &App,
    ) {
        if self.blank.active.is_none() && self.id == Some(id) {
            let Some(range) = hit else { return };
            if !self.readers.contains_key(&id)
                && d.window_tab(h)
                    .is_some_and(|t| t.e.read(cx).selections() == [(range.clone(), false)])
            {
                return;
            }
            if !edit
                && self
                    .readers
                    .get(&id)
                    .is_some_and(|r| r.at_position(range.start))
            {
                return;
            }
        }
        if let Some(origin) = self.position(d, h, cx) {
            self.trail.push(origin);
        }
    }

    pub(super) fn travel(
        &mut self,
        back: bool,
        distance: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.travel_result(back, distance, w, cx);
    }
    fn travel_result(
        &mut self,
        back: bool,
        distance: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> trail::Outcome {
        let Some(target) = self.trail.stack(back).iter().rev().nth(distance).cloned() else {
            return trail::Outcome::Unchanged;
        };
        if self.blank.quick.is_some()
            || self.field_sheet.is_some()
            || self.palette.is_some()
            || self.picture.is_some()
            || self.link_choice.is_some()
        {
            return trail::Outcome::Unchanged;
        }
        let h = w.window_handle();
        let result = self.desk.update(cx, |d, cx| -> vault::Result<_> {
            if d.review.is_some()
                || d.move_progress.is_some()
                || d.window_slides.contains_key(&h.window_id())
            {
                return Err("Завершите текущую операцию перед переходом".into());
            }
            let origin = self
                .position(d, h, cx)
                .ok_or("Завершите ввод перед переходом")?;
            if let Some(serial) = target.linked {
                let (slot, link) = d
                    .window_rows
                    .get(&h.window_id())
                    .and_then(|row| {
                        row.links
                            .iter()
                            .find(|(_, l)| l.visit_id == serial && l.source == target.editor)
                    })
                    .map(|(&slot, l)| (slot, l.clone()))
                    .ok_or("Связанная вкладка перемещена")?;
                let t = d
                    .link_source(link.source)
                    .ok_or("Источник заметки недоступен")?;
                if t.opening
                    || t.conflict.is_some()
                    || t.e.read(cx).is_composing()
                    || d.v.changed(&t.n.path, &t.n.rev)
                {
                    return Err(format!("Заметка изменена или недоступна · {}", t.n.path));
                }
                let path = t.n.path.clone();
                let input = link.prepare(d, cx).ok_or("Связанный вид недоступен")?;
                let editor = link.sync_editor(input, w, cx);
                let exact = path == target.view.path
                    && d.v
                        .buffer_revision(&t.n, &editor.read(cx).value())
                        .is_ok_and(|rev| rev == target.view.revision);
                let blanks = d
                    .window_blanks
                    .get_mut(&h.window_id())
                    .filter(|b| slot < b.len())
                    .ok_or("Вкладка закрыта")?;
                blanks.fill(false);
                blanks[slot] = true;
                if exact {
                    link.queue_folds(&target.view, cx);
                    groups::restore_editor(&editor, &target.view, cx);
                }
                editor.update(cx, |e, cx| e.focus(w, cx));
                d.visit_document(&path);
                cx.notify();
                return Ok((origin, exact, editor, Some(slot)));
            }
            let t = d
                .tabs
                .iter()
                .find(|t| t.in_window(h) && t.e.entity_id() == target.editor)
                .ok_or("Вкладка уже перемещена")?;
            if t.opening || t.e.read(cx).is_composing() {
                return Err("Дождитесь открытия заметки и завершите ввод".into());
            }
            if t.conflict.is_some() || d.v.changed(&t.n.path, &t.n.rev) {
                return Err(format!("Файл изменён или недоступен · {}", t.n.path));
            }
            let editor = t.e.clone();
            let path = t.n.path.clone();
            let exact = t.n.path == target.view.path
                && d.v
                    .buffer_revision(&t.n, &editor.read(cx).value())
                    .ok()
                    .as_ref()
                    == Some(&target.view.revision);
            if let Some(blanks) = d.window_blanks.get_mut(&h.window_id()) {
                blanks.fill(false);
            }
            for tab in d.tabs.iter_mut().filter(|t| t.in_window(h)) {
                tab.popout_selected = tab.e == editor;
            }
            if exact {
                if let Some(t) = d.tabs.iter().find(|t| t.e == editor) {
                    t.live.queue_folds(&target.view, editor.read(cx));
                }
                groups::restore_editor(&editor, &target.view, cx);
            }
            editor.update(cx, |e, cx| e.focus(w, cx));
            d.visit_document(&path);
            cx.notify();
            Ok((origin, exact, editor, None))
        });
        let (origin, exact, editor, slot) = match result {
            Ok(Ok(ok)) => ok,
            Ok(Err(message)) => {
                self.format_error = Some(message);
                cx.notify();
                return trail::Outcome::Unchanged;
            }
            Err(_) => return trail::Outcome::Unchanged,
        };
        self.trail.commit(back, distance, origin);
        self.blank_focus(slot, slot.is_some(), w, cx);
        if slot.is_none() {
            self.id = Some(target.editor);
        }
        self.card_history = None;
        self.embed_press = None;
        self.clear_preview(w, cx);
        self.format_error = None;
        if !exact {
            self.format_error = Some("Заметка изменилась · прежняя позиция пропущена".into());
        } else if slot.is_some() {
            self.link_focus = Some(editor.entity_id());
        } else if target.view.reading == Some(true) {
            if !self.readers.contains_key(&target.editor) {
                self.refresh_reader(w, cx);
            }
            if let Some(reader) = self.readers.get_mut(&target.editor) {
                reader.restore_visit(&target.view, editor.read(cx).selected_range().start);
            }
        } else {
            self.readers.remove(&target.editor);
        }
        cx.notify();
        trail::Outcome::Position(exact)
    }

    pub(super) fn travel_button(&self, back: bool, d: &Desk, cx: &Context<Self>) -> AnyElement {
        let (id, icon, cmd) = if back {
            ("window-back", Icon::Back, Cmd::GoBack)
        } else {
            ("window-forward", Icon::Forward, Cmd::GoForward)
        };
        let label = hotkeys::Command::lookup(&cmd)
            .map(|c| c.label(&d.workspace, d.appearance.language))
            .unwrap_or_default();
        let label = match self.trail.stack(back).last() {
            Some(stop) => format!("{label} · {}", stop.view.path),
            None => label,
        };
        let button = div()
            .id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .size(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .child(d.glyph(icon, 18.))
            .tooltip(move |w, cx| {
                gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
            });
        if !self.trail.available(back) {
            return button.opacity(0.35).into_any_element();
        }
        let hover = d.selected();
        let weak = cx.weak_entity();
        button
            .cursor_pointer()
            .hover(move |b| b.bg(hover))
            .on_click(cx.listener(move |p, _, w, cx| {
                cx.stop_propagation();
                p.travel(back, 0, w, cx)
            }))
            .context_menu(move |mut menu, w, cx| {
                let Some(view) = weak.upgrade() else {
                    return menu;
                };
                let p = view.read(cx);
                let Some(owner) = p.desk.upgrade() else {
                    return menu;
                };
                let d = owner.read(cx);
                let mut previews = trail::Previews::new(d);
                menu = menu
                    .min_w(px(220.))
                    .max_w(px(460.))
                    .max_h(px(420.))
                    .scrollable(true);
                for (i, stop) in p.trail.stack(back).iter().rev().enumerate() {
                    let weak = weak.clone();
                    let expected = Rc::downgrade(stop);
                    let item = crate::navigation::visit_item(
                        i,
                        &stop.point(),
                        &mut previews,
                        d.accent(),
                        cx,
                    );
                    menu = menu.item(item.on_click(move |event, w, cx| {
                        let _ = weak.update(cx, |p, cx| {
                            if let Some(stop) = p
                                .trail
                                .stack(back)
                                .iter()
                                .rev()
                                .nth(i)
                                .filter(|s| expected.ptr_eq(&Rc::downgrade(s)))
                            {
                                if event.modifiers().alt
                                    && p.desk
                                        .read_with(cx, |d, _| d.workspace.page_preview)
                                        .unwrap_or(false)
                                {
                                    let target = stop.point().preview();
                                    let _ = p.desk.update(cx, |d, cx| {
                                        d.preview_visit(target, Some(w.window_handle()), w, cx)
                                    });
                                    cx.notify();
                                } else {
                                    p.travel(back, i, w, cx);
                                }
                            }
                        });
                    }));
                }
                let lang = d.appearance.language;
                let stack = p.trail.stack(back);
                let labels = stack
                    .iter()
                    .rev()
                    .enumerate()
                    .map(|(i, stop)| forget::label(i, &stop.point(), lang))
                    .collect();
                let expected = stack.iter().map(Rc::downgrade).collect::<Vec<_>>();
                let weak = weak.clone();
                forget::menu(menu, back, labels, lang, w, cx, move |action, cx| {
                    let _ = weak.update(cx, |pop, cx| {
                        let current = pop.trail.stack(back);
                        if current.len() == expected.len()
                            && current
                                .iter()
                                .zip(&expected)
                                .all(|(s, k)| k.ptr_eq(&Rc::downgrade(s)))
                            && pop
                                .desk
                                .read_with(cx, |d, cx| !crate::navigation::action_blocked(d, cx))
                                .unwrap_or(false)
                            && pop.trail.forget(back, action).is_ok()
                        {
                            cx.notify();
                        }
                    });
                })
            })
            .into_any_element()
    }
}

impl Stop {
    fn point(&self) -> trail::Point<'_> {
        trail::Point {
            path: &self.view.path,
            linked: self.linked,
            view: Some(&self.view),
            editor: Some(self.editor),
        }
    }
}

impl Popout {
    pub(super) fn mcp_navigation(
        &mut self,
        target: Target,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if a.get("group").is_some() {
            return Err("Specify group or view, not both");
        }
        let back = trail::direction(a)?;
        let h = w.window_handle();
        let stack = self.trail.stack(back);

        let action = self
            .desk
            .read_with(cx, |d, cx| {
                if Target::current(d, h) != Some(target)
                    || d.window_slides.contains_key(&h.window_id())
                {
                    return Err("Focus the target window tab first");
                }
                let (_, serial) = target.note(d, h).ok_or("Select a note or linked tab")?;
                let owner = format!("{:?}/{serial:?}", h.window_id());
                trail::inspect(
                    d,
                    name,
                    a,
                    owner,
                    stack.iter().rev().map(|s| s.point()).collect(),
                    None,
                    cx,
                )
            })
            .map_err(|_| "Workspace closed")??;
        match action {
            trail::Action::Read(v) => Ok(v),
            trail::Action::Preview(target) => {
                let reply = self
                    .desk
                    .update(cx, |d, cx| d.preview_visit(target, Some(h), w, cx))
                    .map_err(|_| "Workspace closed")?;
                cx.notify();
                reply
            }
            trail::Action::Forget(action) => {
                let reply = self.trail.forget(back, action)?;
                cx.notify();
                Ok(reply)
            }
            trail::Action::Go(distance) => Ok(self.travel_result(back, distance, w, cx).reply()),
        }
    }
}
