use super::*;
use crate::{live_table::Cells, paste_html};

impl Desk {
    fn table_paste_state(&mut self, id: EntityId) -> Option<&mut paste_html::PasteState> {
        let tab = self
            .linked_sources
            .get_mut(&id)
            .or_else(|| self.tabs.iter_mut().find(|t| t.e.entity_id() == id))?;
        Some(&mut tab.html_paste)
    }

    pub(super) fn finish_table_paste(
        &mut self,
        id: EntityId,
        ticket: &Arc<()>,
        outcome: &'static str,
    ) {
        if let Some(state) = self.table_paste_state(id) {
            state.finish(ticket, outcome);
        }
    }
}

impl Linked {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn paste_table(
        &self,
        desk: &mut Desk,
        editor: &Entity<EditorState>,
        target: &Target,
        mode: Cells,
        captured: Option<ClipboardItem>,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        let stale = "Место вставки изменилось. Повторите вставку";
        let tab = desk.link_source(self.source).ok_or(stale)?;
        if tab.opening
            || tab.conflict.is_some()
            || tab.picture_paste.pending()
            || tab.html_paste.pending()
            || !tab.e.read(cx).is_editable()
            || tab.e.read(cx).is_composing()
            || desk.v.changed(&tab.n.path, &tab.n.rev)
        {
            return Err("Редактор недоступен для вставки".into());
        }
        let text = captured.as_ref().and_then(|i| i.text());
        let state = editor.read(cx);
        let media = self.table_media().ok_or(stale)?;
        let corner = live_table::Corner::for_span(state, &media, &target.range, false);
        if !desk.workspace.convert_html()
            || !paste_html::rich_table(captured.as_ref(), text.as_deref())
        {
            let text = text.ok_or("В буфере нет текста таблицы")?;
            let edit =
                mode.paste_block(&target.snapshot.to_string(), target.range.clone(), &text)?;
            return desk
                .queue_link_table(cx.weak_entity(), editor, edit, None, Some(corner), w, cx)
                .then_some(())
                .ok_or_else(|| stale.to_owned());
        }

        // Capture both ends of the mirror before releasing the UI thread.
        let source = self.source;
        let visit = self.visit_id;
        let revision = tab.n.rev.clone();
        let path = tab.n.path.clone();
        let session = desk.vault_session.clone();
        let original = live_table::Corner::capture(state, &media);
        let editor = editor.clone();
        let epoch = target.selection_epoch;
        let snapshot = target.snapshot.clone();
        let range = target.range.clone();
        let window = w.window_handle();
        let ticket = desk.table_paste_state(source).ok_or(stale)?.begin();
        let seq = paste_html::sequence();
        let input = snapshot.clone();
        let job = cx.background_executor().spawn(async move {
            let paste = paste_html::read_html(text.as_deref().filter(|s| !s.is_empty()), seq);
            let tsv = paste_html::table_text(paste.map(Some), text)?;
            mode.paste_block(&input.to_string(), range, &tsv)
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |d, cx| {
                    let Some(tab) = d.link_source(source).filter(|t| t.html_paste.owns(&ticket))
                    else {
                        return;
                    };
                    let state = editor.read(cx);
                    let valid = Arc::ptr_eq(&session, &d.vault_session)
                        && d.workspace.convert_html()
                        && !tab.opening
                        && tab.conflict.is_none()
                        && tab.n.path == path
                        && tab.n.rev == revision
                        && !tab.e.read(cx).is_composing()
                        && !state.is_composing()
                        && state.focus_handle(cx).is_focused(w)
                        && w.is_window_active()
                        && state.selection_epoch() == epoch
                        && ropes_are_instances(state.text(), &snapshot)
                        && d.mirror_for(&editor).is_some_and(|l| {
                            l.source == source
                                && l.visit_id == visit
                                && l.table_media().is_some_and(|m| {
                                    live_table::Corner::capture(state, &m) == original
                                })
                        })
                        && !d.v.changed(&path, &revision);
                    if !valid {
                        d.finish_table_paste(source, &ticket, "cancelled");
                        d.status = stale.into();
                    } else {
                        match result {
                            Err(message) => {
                                d.finish_table_paste(source, &ticket, "failed");
                                d.status = message;
                            }
                            Ok(edit) => {
                                let queued = d
                                    .prepare_link_table(&editor, edit, None, Some(corner), cx)
                                    .is_some_and(|mut pending| {
                                        pending.paste_ticket = Some(ticket.clone());
                                        d.queue_prepared_table(
                                            cx.weak_entity(),
                                            &editor,
                                            pending,
                                            w,
                                            cx,
                                        )
                                    });
                                if !queued {
                                    d.finish_table_paste(source, &ticket, "cancelled");
                                    d.status = stale.into();
                                }
                            }
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Ok(())
    }
}
