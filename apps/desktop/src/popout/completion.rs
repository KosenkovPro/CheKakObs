use super::*;

impl Popout {
    pub(crate) fn completion_editor(&self, id: EntityId) -> bool {
        self.id == Some(id)
            && self.blank.active.is_none()
            && !self.readers.contains_key(&id)
            && self.palette.is_none()
            && self.field_sheet.is_none()
            && self.picture.is_none()
            && self.link_choice.is_none()
            && self.blank.quick.is_none()
    }

    pub(super) fn sync_link_completion(
        &self,
        parent: &Entity<Desk>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let d = parent.read(cx);
        if !d.wiki.windows.contains_key(&h.window_id()) {
            return;
        }
        let enabled = d
            .window_tab(h)
            .is_some_and(|t| self.completion_editor(t.e.entity_id()))
            && !d.window_slides.contains_key(&h.window_id())
            && d.has_window(h);
        parent.update(cx, |d, cx| {
            if enabled {
                d.sync_wiki(w, cx);
            }
            if !enabled
                || d.wiki
                    .windows
                    .get(&h.window_id())
                    .is_some_and(|slot| slot.popup.is_none())
            {
                d.wiki.windows.remove(&h.window_id());
            }
        });
    }

    pub(super) fn completion_action(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let _ = self.desk.update(cx, |d, cx| d.wiki_action(key, w, cx));
    }

    pub(super) fn turn_completion(
        &mut self,
        motion: crate::wiki::Motion,
        stamp: &std::sync::Arc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self
            .desk
            .update(cx, |d, cx| d.scroll_wiki(motion, stamp, w, cx));
        cx.notify();
    }

    pub(super) fn accept_completion(
        &mut self,
        index: usize,
        stamp: &std::sync::Arc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self
            .desk
            .update(cx, |d, cx| d.accept_wiki(index, stamp, w, cx));
    }

    pub(super) fn completion_history(
        &mut self,
        undo: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.id.is_some_and(|id| self.completion_editor(id)) {
            let _ = self.desk.update(cx, |d, cx| d.wiki_history(undo, w, cx));
        }
    }
}
