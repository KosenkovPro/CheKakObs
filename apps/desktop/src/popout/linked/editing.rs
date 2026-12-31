use super::*;
mod main_strip;
use std::collections::BTreeMap;

// Construct both strips before moving the writer. Blank indices include linked
// views, and converting a note and a mirror in one window can shift both.
#[derive(Default)]
struct Strip {
    notes: Vec<EntityId>,
    selected: Option<EntityId>,
    blanks: Vec<bool>,
    slots: vault::EmptySlots,
    links: BTreeMap<usize, Rc<Linked>>,
    quick_tabs: BTreeMap<usize, tabs::QuickTab>,
}

impl Strip {
    fn blank(&mut self, link: Option<Rc<Linked>>, active: bool) {
        self.slots.insert(self.notes.len());
        if let Some(link) = link {
            self.links.insert(self.blanks.len(), link);
        }
        self.blanks.push(active);
    }

    fn plan(
        d: &Desk,
        h: AnyWindowHandle,
        source: EntityId,
        replace: Option<Rc<Linked>>,
        destination: Option<usize>,
    ) -> vault::Result<Self> {
        let row = d
            .window_rows
            .get(&h.window_id())
            .ok_or("Окно закрывается")?;
        let notes = d.window_tabs(h);
        let blanks = d
            .window_blanks
            .get(&h.window_id())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let current = d.window_tab(h).map(|t| t.e.entity_id());
        let mut out = Self::default();
        let mut replaced = false;
        for pos in 0..notes.len() + blanks.len() {
            let i = row.slots.logical(pos, notes.len(), 0);
            if let Some(t) = notes.get(i) {
                let id = t.e.entity_id();
                if id == source {
                    let link = replace.clone().ok_or("Редактор уже перемещён")?;
                    out.blank(
                        Some(link),
                        destination.is_none() && current == Some(id) && !blanks.contains(&true),
                    );
                    replaced = true;
                } else {
                    if destination.is_none() && current == Some(id) {
                        out.selected = Some(id);
                    }
                    out.notes.push(id);
                }
            } else {
                let index = i - notes.len();
                let active = *blanks.get(index).ok_or("Изменился порядок вкладок")?;
                if destination == Some(index) {
                    if !active || row.links.get(&index).is_none_or(|l| l.source != source) {
                        return Err("Связанная вкладка изменилась".into());
                    }
                    out.selected = Some(source);
                    out.notes.push(source);
                } else {
                    if let Some(q) = row.quick_tabs.get(&index) {
                        out.quick_tabs.insert(out.blanks.len(), q.clone());
                    }
                    out.blank(
                        row.links.get(&index).cloned(),
                        active && destination.is_none(),
                    );
                }
            }
        }
        if replaced != replace.is_some() || (destination.is_some() && out.selected != Some(source))
        {
            return Err("Изменился состав вкладок".into());
        }
        out.slots.retain_notes(out.notes.len());
        Ok(out)
    }

    fn apply(self, d: &mut Desk, h: AnyWindowHandle) {
        let row = d.window_rows.entry(h.window_id()).or_default();
        row.slots = self.slots;
        row.links = self.links;
        row.quick_tabs = self.quick_tabs;
        if self.blanks.is_empty() {
            d.window_blanks.remove(&h.window_id());
        } else {
            d.window_blanks.insert(h.window_id(), self.blanks);
        }
        let ranks: std::collections::HashMap<_, _> = self
            .notes
            .into_iter()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        for t in &mut d.tabs {
            let id = t.e.entity_id();
            if let Some(&rank) = ranks.get(&id) {
                t.popout = Some(h);
                t.popout_order = rank;
                t.popout_selected = self.selected == Some(id);
            }
        }
    }
}

impl Popout {
    pub(in crate::popout) fn can_transfer(&self, cx: &App) -> bool {
        self.palette.is_none()
            && self.field_sheet.is_none()
            && self.blank.quick.is_none()
            && self.picture.is_none()
            && self.link_choice.is_none()
            && !self.blank.input.read(cx).is_composing()
    }

    pub(crate) fn promote_link_for_action(
        &mut self,
        index: usize,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.blank.active != Some(index)
            || !self.can_transfer(cx)
            || self.pending_property.is_some()
            || self.search.input.read(cx).is_composing()
        {
            return false;
        }
        let h = w.window_handle();
        if !self
            .desk
            .read_with(cx, |d, _| {
                d.linked_tab(h, index).is_some_and(|link| link.source == id)
            })
            .unwrap_or(false)
        {
            return false;
        }
        self.edit_linked(index, w, cx);
        if self.format_error.is_some() {
            return false;
        }
        let Ok(Some(editor)) = self.desk.read_with(cx, |d, cx| {
            let t = d.window_tab(h)?;
            (t.e.entity_id() == id
                && !t.opening
                && !t.e.read(cx).is_composing()
                && !d
                    .window_blanks
                    .get(&h.window_id())
                    .is_some_and(|b| b.contains(&true)))
            .then(|| t.e.clone())
        }) else {
            return false;
        };
        // Synchronize the view before the next render so palette and history
        // actions see the selected writer, including a same-window transfer.
        self.blank_focus(None, false, w, cx);
        self.id = Some(id);
        self.resume_editor = false;
        editor.update(cx, |e, cx| e.focus(w, cx));
        cx.notify();
        true
    }

    pub(in crate::popout) fn edit_linked(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blank.active != Some(index) || !self.can_transfer(cx) {
            return;
        }
        let h = w.window_handle();
        let desk = self.desk.clone();
        let result = self.owner.update(cx, |_, main, cx| {
            desk.update(cx, |d, cx| -> vault::Result<_> {
                if !d.has_window(h)
                    || d.move_progress.is_some()
                    || d.review.is_some()
                    || d.window_slides.contains_key(&h.window_id())
                {
                    return Err("Завершите текущую операцию перед редактированием".into());
                }
                let link = d
                    .linked_tab(h, index)
                    .ok_or("Связанная вкладка уже закрыта")?;
                let id = link.source;
                if d.linked_base_edit(h, index) {
                    d.guard_base_blocks(Some(h), cx);
                    return Err(d.status.clone());
                }
                if !d.guard_move_note(id, cx) || !d.finish_periodic(cx) {
                    return Err(d.status.clone());
                }
                let t = d.link_source(id).ok_or("Исходная заметка недоступна")?;
                let path = t.n.path.clone();
                let editor = t.e.clone();
                let state = editor.read(cx);
                if t.opening || state.is_composing() || !state.is_editable() {
                    return Err("Завершите ввод в исходном редакторе".into());
                }
                if t.conflict.is_some() || d.v.changed(&path, &t.n.rev) {
                    return Err(format!(
                        "Сначала обновите заметку или разрешите конфликт · {path}"
                    ));
                }
                let old = t.popout;
                if old.is_some_and(|handle| d.window_slides.contains_key(&handle.window_id())) {
                    return Err("Сначала завершите показ слайдов".into());
                }
                let mirror = link
                    .mirror
                    .borrow()
                    .as_ref()
                    .map(|m| (m.editor.clone(), m.capture(t, cx)))
                    .ok_or("Дождитесь открытия связанного вида")?;
                let (mirror, mut here) = mirror;
                groups::track_ranges(&mut here, mirror.read(cx).text(), state.text());
                let revision = d.v.buffer_revision(&t.n, &state.value())?;
                here.revision = revision.clone();
                let mut previous = t.capture(&editor, cx);
                previous.revision = revision;
                let mut reader_anchor = None;
                if let Some(handle) = old {
                    let capture = |p: &Popout, cx: &App| -> vault::Result<_> {
                        if !p.can_transfer(cx) {
                            return Err("Завершите действие в исходном окне".into());
                        }
                        Ok(p.readers
                            .get(&id)
                            .map(|r| r.scroll.capture(editor.read(cx).text())))
                    };
                    reader_anchor = if handle == h {
                        capture(self, cx)?
                    } else {
                        handle
                            .update(cx, |_, other, cx| {
                                let view = Root::read(other, cx)
                                    .view()
                                    .clone()
                                    .downcast::<Popout>()
                                    .map_err(|_| "Окно редактора недоступно".to_string())?;
                                capture(view.read(cx), cx)
                            })
                            .map_err(|_| "Окно редактора закрыто")??
                    };
                }
                if let Some(anchor) = reader_anchor {
                    previous.set_text_anchor(anchor.map(|(at, _)| (at, 0)));
                    previous.scroll = (0, 0);
                }
                let replacement = old.map(|_| {
                    Linked::from_position(
                        id,
                        previous.clone(),
                        t.window_pinned(),
                        editor.read(cx).text(),
                    )
                });
                let target = Strip::plan(
                    d,
                    h,
                    id,
                    replacement.clone().filter(|_| old == Some(h)),
                    Some(index),
                )?;
                let other = if let Some(handle) = old.filter(|old| *old != h) {
                    Some((handle, Strip::plan(d, handle, id, replacement, None)?))
                } else {
                    None
                };
                if let Some((handle, plan)) = &other {
                    plan.release_focus(*handle, &editor, cx)?;
                }
                if let Some(t) = d.linked_sources.remove(&id) {
                    if let Some(split) = &mut d.split {
                        split.state.current.push(path.clone());
                    }
                    d.tabs.push(t);
                }
                if old.is_none()
                    && let Some(t) = d.tabs.iter_mut().find(|t| t.e.entity_id() == id)
                {
                    t.main_position = Some((previous.clone(), editor.read(cx).text().clone()));
                }
                if old.is_none() && d.tabs.get(d.active).is_some_and(|t| t.e.entity_id() == id) {
                    if editor.read(cx).focus_handle(cx).is_focused(main) {
                        d.view_focus.focus(main, cx);
                    }
                    let t = &d.tabs[d.active];
                    if !t.reading {
                        previous.reading_anchor = previous.scroll_anchor.map(|(at, _)| (at, 0));
                        previous.reading_y = previous.scroll.1;
                        t.reading_scroll.restore(&previous, editor.read(cx).text());
                    }
                }
                if let Some((handle, plan)) = other {
                    plan.apply(d, handle);
                }
                target.apply(d, h);
                if let Some(writer) = d.tabs.iter_mut().find(|t| t.e == editor) {
                    writer.popout_pin = Some(link.pinned.get());
                    writer.live.queue_folds(&here, editor.read(cx));
                }
                groups::restore_editor(&editor, &here, cx);
                d.visit_document(&path);
                d.reload_page(cx);
                d.preview_draft(&editor, cx);
                cx.notify();
                Ok(id)
            })
        });
        self.format_error = match result {
            Ok(Ok(Ok(id))) => {
                self.readers.remove(&id);
                self.link_focus = None;
                self.resume_editor = true;
                None
            }
            Ok(Ok(Err(e))) => Some(e),
            _ => Some("Главное окно недоступно".into()),
        };
        cx.notify();
    }
}

impl Tab {
    pub(crate) fn window_pinned(&self) -> bool {
        self.popout_pin.unwrap_or(self.pinned)
    }

    pub(crate) fn return_to_main(&mut self, cx: &mut App) {
        if let Some((mut view, before)) = self.main_position.take()
            && !self.e.read(cx).is_composing()
        {
            groups::track_ranges(&mut view, &before, self.e.read(cx).text());
            if let Some((at, _)) = self.reading_scroll.capture(self.e.read(cx).text()) {
                view.set_text_anchor(Some((at, 0)));
            }
            self.live.queue_folds(&view, self.e.read(cx));
            groups::restore_editor(&self.e, &view, cx);
        }
        self.clear_popout();
    }

    pub(crate) fn clear_popout(&mut self) {
        self.open_window_reader.set(false);
        self.popout = None;
        self.popout_selected = false;
        self.main_position = None;
        self.popout_pin = None;
    }
}

impl Strip {
    fn release_focus(
        &self,
        window: AnyWindowHandle,
        editor: &Entity<EditorState>,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        let active = self.blanks.iter().position(|b| *b);
        window
            .update(cx, |_, other, cx| {
                let view = Root::read(other, cx)
                    .view()
                    .clone()
                    .downcast::<Popout>()
                    .map_err(|_| "Окно редактора недоступно".to_owned())?;
                view.update(cx, |p, cx| {
                    if !p.can_transfer(cx) {
                        return Err("Завершите действие в исходном окне".into());
                    }
                    if p.blank.active.is_some() {
                        p.blank.active = active;
                    }
                    if editor.read(cx).focus_handle(cx).is_focused(other) {
                        other.blur(cx);
                    }
                    p.readers.remove(&editor.entity_id());
                    cx.notify();
                    Ok(())
                })
            })
            .map_err(|_| "Окно редактора закрыто")?
    }
}

impl Desk {
    pub(crate) fn resume_linked_in_main(&mut self, cx: &mut Context<Self>) -> vault::Result<()> {
        let tab = self.tabs.get(self.active).ok_or("Нет активной заметки")?;
        let handle = tab.popout.ok_or("Редактор уже перемещён")?;
        if tab.opening
            || tab.conflict.is_some()
            || tab.e.read(cx).is_composing()
            || self.window_slides.contains_key(&handle.window_id())
            || self.review.is_some()
        {
            return Err("Завершите ввод или действие в отдельном окне".into());
        }
        let editor = tab.e.clone();
        let id = editor.entity_id();
        let mut previous = tab.capture(&editor, cx);
        let (mut here, before) = tab
            .main_position
            .clone()
            .ok_or("Нет сохранённого положения")?;
        groups::track_ranges(&mut here, &before, editor.read(cx).text());
        if let Some((at, _)) = tab.reading_scroll.capture(editor.read(cx).text()) {
            here.set_text_anchor(Some((at, 0)));
        }
        let reader_anchor = handle
            .update(cx, |_, other, cx| {
                let view = Root::read(other, cx)
                    .view()
                    .clone()
                    .downcast::<Popout>()
                    .ok()?;
                view.read(cx)
                    .readers
                    .get(&id)
                    .map(|r| r.scroll.capture(editor.read(cx).text()))
            })
            .map_err(|_| "Окно редактора закрыто")?;
        if let Some(anchor) = reader_anchor {
            previous.set_text_anchor(anchor.map(|(at, _)| (at, 0)));
            previous.scroll = (0, 0);
        }
        let link = Linked::from_position(id, previous, tab.window_pinned(), editor.read(cx).text());
        let plan = Strip::plan(self, handle, id, Some(link), None)?;
        plan.release_focus(handle, &editor, cx)?;
        plan.apply(self, handle);
        let tab = &mut self.tabs[self.active];
        tab.clear_popout();
        tab.reading = false;
        tab.outline.clear_restore();
        tab.live.queue_folds(&here, editor.read(cx));
        groups::restore_editor(&editor, &here, cx);
        cx.notify();
        Ok(())
    }
}
