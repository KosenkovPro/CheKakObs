use super::*;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;

const STALE: &str = "Задача изменилась. Выберите её ещё раз";

pub(crate) struct Intent {
    writer: EntityId,
    mirror: EntityId,
    source: Rope,
    revision: String,
    path: String,
    action: Change,
}

enum Change {
    Text(usize),
    Embedded(Arc<vault::LiveNotes>, vault::Task),
}

impl Linked {
    pub(crate) fn task_intent(&self, d: &Desk, mark: usize, cx: &App) -> Option<Intent> {
        self.intent(d, Change::Text(mark), cx)
    }

    pub(crate) fn card_task_intent(
        &self,
        d: &Desk,
        page: &Arc<vault::LiveNotes>,
        task: vault::Task,
        cx: &App,
    ) -> Option<Intent> {
        let tab = d.link_source(self.source)?;
        let (shown, positions, _) = self.cards()?.snapshot(tab, cx).ok()??;
        if !Arc::ptr_eq(page, &shown)
            || !positions.iter().any(|&(i, sheet)| {
                page.cards[i]
                    .page_rows(sheet)
                    .iter()
                    .any(|row| row.task.as_ref().is_some_and(|t| t.same_snapshot(&task)))
            })
            || !d.current_link_origin(&tab.n.path, &task.path, &page.sources, cx)
        {
            return None;
        }
        if task.path == tab.n.path {
            let mut mark = None;
            tab.each_inline_span(cx, |row, range, style| {
                if row == task.row as usize
                    && matches!(style,vault::LiveStyle::Task(done) if *done==task.done)
                {
                    mark = Some(range.start + 1);
                }
            })
            .ok()?;
            return self.task_intent(d, mark?, cx);
        }
        // Mirror pages can have different folds. The synchronized generation
        // above identifies the writer's page for source checks and undo.
        let (writer, _, _) = tab.visible_note_cards(cx).ok()??;
        self.intent(d, Change::Embedded(writer, task), cx)
    }

    fn intent(&self, d: &Desk, action: Change, cx: &App) -> Option<Intent> {
        let (_, editor) = d.linked_input(self, cx).ok()?;
        let tab = d.link_source(self.source)?;
        let task = Intent {
            writer: self.source,
            mirror: editor.entity_id(),
            source: editor.read(cx).committed_text().clone(),
            revision: tab.n.rev.clone(),
            path: tab.n.path.clone(),
            action,
        };
        task.current(self, d, cx).then_some(task)
    }

    pub(crate) fn press_task(&self, d: &Desk, ev: &MouseDownEvent, cx: &App) -> bool {
        let mirror = self.mirror.borrow();
        let Some(m) = mirror.as_ref() else {
            return false;
        };
        m.task_press.take();
        if ev.button != MouseButton::Left
            || ev.click_count != 1
            || ev.modifiers != Modifiers::default()
        {
            return false;
        }
        let Some(mark) = m.styles.task_at(m.editor.read(cx), ev.position) else {
            return false;
        };
        let Some(intent) = self.task_intent(d, mark, cx) else {
            return false;
        };
        m.task_press.replace(Some((ev.position, intent)));
        true
    }

    pub(crate) fn release_task(&self, ev: &MouseUpEvent, cx: &App) -> Option<Intent> {
        let mirror = self.mirror.borrow();
        let m = mirror.as_ref()?;
        let (start, intent) = m.task_press.take()?;
        (ev.button == MouseButton::Left
            && ev.modifiers == Modifiers::default()
            && (start.x - ev.position.x).abs() <= px(3.)
            && (start.y - ev.position.y).abs() <= px(3.)
            && m.styles.task_at(m.editor.read(cx), ev.position)
                == match intent.action {
                    Change::Text(mark) => Some(mark),
                    _ => None,
                })
        .then_some(intent)
    }
}

impl Intent {
    fn current(&self, link: &Linked, d: &Desk, cx: &App) -> bool {
        if !d.live_for(link.source)
            || d.jump_busy(cx)
            || d.mcp_dialog_open()
            || cx.has_active_drag()
            || d.zoom.is_some()
            || self.writer != link.source
            || link.inline_preview(cx) != Some(true)
        {
            return false;
        }
        let Some(t) = d.link_source(link.source) else {
            return false;
        };
        let Ok((path, e)) = d.linked_input(link, cx) else {
            return false;
        };
        path == self.path
            && t.n.rev == self.revision
            && e.entity_id() == self.mirror
            && t.e.read(cx).is_editable()
            && !t.picture_paste.pending()
            && ropes_are_instances(&self.source, e.read(cx).committed_text())
    }
    fn verify(
        &self,
        d: &Desk,
        window: Option<AnyWindowHandle>,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        let tab = match window {
            Some(h) => d.window_tab(h),
            None => d.tabs.get(d.active),
        }
        .ok_or(STALE)?;
        if tab.e.entity_id() != self.writer
            || tab.popout != window
            || tab.n.path != self.path
            || (tab.n.rev != self.revision && !tab.local_saves.connects(&self.revision, &tab.n.rev))
            || tab.e.read(cx).committed_text() != &self.source
            || !tab.e.read(cx).is_editable()
            || tab.opening
            || tab.conflict.is_some()
            || tab.e.read(cx).is_composing()
            || d.v.changed(&tab.n.path, &tab.n.rev)
            || tab.picture_paste.pending()
        {
            return Err(STALE.into());
        }
        if let Change::Embedded(page, task) = &self.action
            && (!tab.has_live_card(page, cx)
                || !d.current_link_origin(&tab.n.path, &task.path, &page.sources, cx))
        {
            return Err(STALE.into());
        }
        Ok(())
    }
}

impl Desk {
    pub(crate) fn main_mirror_task(
        &mut self,
        target: PaneTarget,
        task: Intent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .pane_link(target)
            .is_some_and(|link| task.current(link, self, cx))
            || !self.try_edit_main_link(target, w, cx)
        {
            return false;
        }
        let result = task.verify(self, None, cx).and_then(|_| match task.action {
            Change::Text(mark) => self.toggle_live(task.writer, mark, w, cx),
            Change::Embedded(page, task) => self
                .change_task_from_card(task, &page, w, cx)
                .then_some(())
                .ok_or_else(|| self.status.clone()),
        });
        if let Err(message) = result {
            self.status = message;
            cx.notify();
            return false;
        }
        true
    }
}

impl Popout {
    pub(crate) fn window_mirror_task(
        &mut self,
        task: Intent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(i) = self.blank.active else {
            return false;
        };
        let h = w.window_handle();
        if !self.can_transfer(cx)
            || self.search.input.read(cx).is_composing()
            || !self
                .desk
                .read_with(cx, |d, cx| {
                    d.linked_tab(h, i)
                        .is_some_and(|link| task.current(&link, d, cx))
                })
                .unwrap_or(false)
        {
            return false;
        }
        if !self.promote_link_for_action(i, task.writer, w, cx) {
            return false;
        }
        let valid = self
            .desk
            .update(cx, |d, cx| task.verify(d, Some(h), cx))
            .is_ok_and(|r| r.is_ok());
        let applied = if !valid {
            self.format_error = Some(STALE.into());
            false
        } else {
            match task.action {
                Change::Text(mark) => {
                    self.format_error = self
                        .desk
                        .update(cx, |d, cx| d.toggle_live(task.writer, mark, w, cx))
                        .unwrap_or_else(|_| Err(STALE.into()))
                        .err();
                    self.format_error.is_none()
                }
                Change::Embedded(page, embedded) => {
                    self.card_task(task.writer, embedded, Some(page), None, w, cx)
                }
            }
        };
        cx.notify();
        applied
    }
}
