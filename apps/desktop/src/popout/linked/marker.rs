use super::*;
use crate::preview::NoteAction;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;

pub(crate) struct Visit {
    editor: EntityId,
    source: Rope,
    path: String,
    revision: String,
    live: bool,
    action: NoteAction,
}

impl Linked {
    pub(crate) fn hover_destination(&self, ev: &MouseMoveEvent, cx: &App) -> Option<String> {
        let mirror = self.mirror.borrow();
        let m = mirror.as_ref()?;
        m.styles.link_at(m.editor.read(cx), ev.position)
    }

    fn remember_reference(&self, at: usize) {
        if let Some(m) = self.mirror.borrow().as_ref() {
            m.last_reference.set(Some(at));
        }
    }

    pub(crate) fn visit_reference(
        &self,
        tab: &Tab,
        editor: &Entity<EditorState>,
        w: &mut Window,
        cx: &mut App,
    ) -> vault::Result<String> {
        let state = editor.read(cx);
        if state.selections().len() != 1
            || cx.has_active_drag()
            || state.context_menu_capabilities().is_masked()
        {
            return Err("Завершите действие и оставьте один курсор".into());
        }
        let selected = state.selected_range();
        let previous = self
            .mirror
            .borrow()
            .as_ref()
            .and_then(|m| m.last_reference.get());
        let mut back = None;
        let mut forward = None;
        let mut boundary = None;
        tab.each_inline_span(cx, |_, span, style| {
            let vault::LiveStyle::Footnote { body, .. } = style else {
                return;
            };
            if selected.start >= body.start
                && selected.end <= body.end
                && (back.is_none() || previous == Some(span.start))
            {
                back = Some(span.clone());
            }
            if span.contains(&selected.start) && selected.end <= span.end {
                forward = Some((span.start, body.clone()));
            } else if selected.is_empty() && span.end == selected.start {
                boundary = Some((span.start, body.clone()));
            }
        })
        .map_err(|_| "Дождитесь обновления разметки сносок")?;
        let target = if let Some(range) = back {
            range
        } else if let Some((at, body)) = forward.or(boundary) {
            self.remember_reference(at);
            body
        } else {
            return Err("Поместите курсор на ссылку или в текст сноски".into());
        };
        reveal(editor, target, w, cx);
        Ok(String::new())
    }

    pub(crate) fn release_visual(&self, d: &Desk, ev: &MouseUpEvent, cx: &App) -> Option<Visit> {
        self.marker_visit(d, self.cards()?.release_visual(ev)?, cx)
    }

    pub(crate) fn marker_visit(&self, d: &Desk, action: NoteAction, cx: &App) -> Option<Visit> {
        let tab = d.link_source(self.source)?;
        let editor = self.editor()?;
        let visit = Visit {
            editor: editor.entity_id(),
            source: editor.read(cx).committed_text().clone(),
            path: tab.n.path.clone(),
            revision: tab.n.rev.clone(),
            live: d.workspace.live,
            action,
        };
        visit.current(d, self, cx)?;
        Some(visit)
    }

    // Remember the projection before the input changes the active line.
    // Leave mouse-down unconsumed so dragging still selects text.
    pub(crate) fn press_marker(&self, d: &Desk, ev: &MouseDownEvent, cx: &App) {
        let mirror = self.mirror.borrow();
        let Some(m) = mirror.as_ref() else { return };
        m.marker_press.take();
        if !d.workspace.live {
            return;
        }
        let action = match m.styles.marker_at(m.editor.read(cx), ev) {
            Some(live::Hit::Tag(name, toggle)) => NoteAction::Command(Cmd::SearchTag(name, toggle)),
            Some(live::Hit::Footnote(at, range)) => NoteAction::EditorJump(Some(at), range),
            _ => return,
        };
        if let Some(visit) = self.marker_visit(d, action, cx) {
            m.marker_press.replace(Some((ev.position, visit)));
        }
    }

    pub(crate) fn take_marker(&self, event: &ClickEvent) -> Option<Visit> {
        let (point, visit) = self.mirror.borrow().as_ref()?.marker_press.take()?;
        let ClickEvent::Mouse(mouse) = event else {
            return None;
        };
        let pos = event.position();
        (point == mouse.down.position
            && event.modifiers() == mouse.down.modifiers
            && (pos.x - point.x).abs() <= px(3.)
            && (pos.y - point.y).abs() <= px(3.))
        .then_some(visit)
    }
}

fn reveal(
    editor: &Entity<EditorState>,
    range: std::ops::Range<usize>,
    w: &mut Window,
    cx: &mut App,
) {
    editor.update(cx, |state, cx| {
        groups::reveal_selections(state, std::iter::once(&range), cx);
        state.set_selected_range(range, cx);
        state.focus(w, cx);
    });
    w.refresh();
}

impl Visit {
    fn current(&self, d: &Desk, link: &Linked, cx: &App) -> Option<Entity<EditorState>> {
        let navigation = matches!(&self.action, NoteAction::Command(Cmd::Link(..) | Cmd::LinkBeside(..) | Cmd::WindowLink(..)));
        if d.jump_busy(cx)
            || d.mcp_dialog_open()
            || cx.has_active_drag()
            || (!navigation && (self.live != d.workspace.live
                || link.inline_preview(cx) != Some(self.live)
                || (!self.live && !matches!(&self.action, NoteAction::EditorJump(None, _)))))
        {
            return None;
        }
        let tab = d.link_source(link.source)?;
        let (path, editor) = d.linked_input(link, cx).ok()?;
        if tab.n.rev != self.revision
            || path != self.path
            || editor.entity_id() != self.editor
            || !ropes_are_instances(&self.source, editor.read(cx).committed_text())
        {
            return None;
        }
        if navigation {
            return (d.zoom.is_none() && d.picker.is_none()).then_some(editor);
        }
        match &self.action {
            NoteAction::MirrorImage(image, marker)
                if d.zoom.is_none() && d.v.local_media(image) == Some(vault::LocalMedia::Picture)
                    && !d.v.changed(&path, &self.revision)
                    && tab.surface().pictures_for(&editor, cx).ok()?.iter().any(|(_, at, file)| {
                        file == image && marker.is_none_or(|wanted| wanted == *at)
                    }) => {}
            NoteAction::Command(Cmd::SearchTag(..)) if d.workspace.search_enabled => {}
            NoteAction::EditorJump(at, range)
                if self.source.try_slice(range.clone()).is_ok()
                    && (at.is_some() || !d.v.changed(&path, &self.revision)) => {}
            _ => return None,
        }
        Some(editor)
    }
}

impl Desk {
    pub(crate) fn main_mirror_marker(
        &mut self,
        target: PaneTarget,
        visit: Visit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(link) = self.pane_link(target).cloned() else {
            return false;
        };
        if visit.current(self, &link, cx).is_none()
            || !target.focus(self, w, cx)
            || !self
                .selected_link(false)
                .is_some_and(|l| Rc::ptr_eq(&link, l))
            || visit.current(self, &link, cx).is_none()
        {
            return false;
        }
        match visit.action {
            NoteAction::MirrorImage(path, marker) => {
                if let Some(at) = marker && let Some(editor) = link.editor() {
                    live::video::reveal_embed(at, &editor, cx);
                }
                self.dismiss_hover(cx);
                self.show_picture(Some(path), w, cx);
            }
            NoteAction::Command(cmd) => self.action(cmd, w, cx),
            NoteAction::EditorJump(at, range) => {
                if let Some(old) = self.visit(cx) {
                    self.back.push(old);
                    self.ahead.clear();
                }
                if let Some(at) = at {
                    link.remember_reference(at);
                }
                self.reveal_link_range(link.source, range, w, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}

impl Popout {
    pub(crate) fn window_mirror_marker(
        &mut self,
        visit: Visit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.blank.active else {
            return;
        };
        if !self.can_transfer(cx) || self.search.input.read(cx).is_composing() {
            return;
        }
        let h = w.window_handle();
        let Ok(Some(editor)) = self.desk.read_with(cx, |d, cx| {
            if !d.window_blanks.get(&h.window_id())?.get(slot).copied()?
                || d.window_slides.contains_key(&h.window_id())
            {
                return None;
            }
            let link = d.linked_tab(h, slot)?;
            let editor = visit.current(d, &link, cx)?;
            if let NoteAction::EditorJump(Some(at), _) = &visit.action {
                link.remember_reference(*at);
            }
            Some(editor)
        }) else {
            return;
        };
        match visit.action {
            NoteAction::Command(Cmd::SearchTag(tag, toggle)) => {
                self.search_tag(&tag, toggle, w, cx)
            }
            NoteAction::MirrorImage(path, marker) => {
                if let Some(at) = marker {
                    live::video::reveal_embed(at, &editor, cx);
                }
                self.clear_preview(w, cx);
                self.install_picture(editor.entity_id(), path, w, cx);
            }
            NoteAction::Command(cmd) => self.route_link(cmd, w, cx),
            NoteAction::EditorJump(_, range) => {
                self.remember_current(w, cx);
                reveal(&editor, range, w, cx);
            }
            _ => return,
        }
        cx.notify();
    }
}
