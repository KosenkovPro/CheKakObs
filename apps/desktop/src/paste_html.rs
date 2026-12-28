use super::*;

pub(super) fn available() -> bool {
    #[cfg(all(windows, not(test)))]
    {
        use windows_sys::Win32::System::DataExchange::{
            IsClipboardFormatAvailable, RegisterClipboardFormatW,
        };
        // A static UTF-16 name, no clipboard data or borrowed pointers.
        unsafe {
            let format = RegisterClipboardFormatW(windows_sys::w!("HTML Format"));
            format != 0 && IsClipboardFormatAvailable(format) != 0
        }
    }
    #[cfg(any(not(windows), test))]
    {
        !cfg!(test)
    }
}

fn sequence() -> u32 {
    #[cfg(all(windows, not(test)))]
    unsafe {
        windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
    }
    #[cfg(any(not(windows), test))]
    {
        0
    }
}

// Read only in response to Paste. The two formats must belong to the same
// clipboard text. On X11 the owner may be this very UI thread.
#[cfg(not(test))]
fn clipboard_html(expected: Option<&str>) -> Option<String> {
    let mut clipboard = arboard::Clipboard::new().ok()?;
    let html = clipboard.get().html().ok()?;
    if html.len() > 1_048_576 {
        return None;
    }
    if let Some(expected) = expected {
        let text = clipboard.get_text().ok()?;
        if text != expected && text.replace("\r\n", "\n") != expected.replace("\r\n", "\n") {
            return None;
        }
    }
    Some(html)
}

#[cfg(test)]
fn clipboard_html(_: Option<&str>) -> Option<String> {
    None
}

impl Desk {
    pub(super) fn apply_html_paste(
        &mut self,
        id: EntityId,
        paste: vault::web::HtmlPaste,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id)
            .ok_or("Заметка закрыта")?;
        let state = tab.e.read(cx);
        if tab.opening
            || tab.conflict.is_some()
            || tab.picture_paste.pending()
            || !state.is_editable()
            || state.is_composing()
            || self.v.changed(&tab.n.path, &tab.n.rev)
        {
            return Err("Редактор недоступен для вставки".into());
        }
        let src = state.value();
        let selections = state.selections();
        if src.contains('|') {
            let rows = vault::markdown_rows(&src);
            if selections
                .iter()
                .any(|(r, _)| vault::in_cell(&rows, r.start) || vault::in_cell(&rows, r.end))
            {
                if let Some(tsv) = paste.table_tsv {
                    let [(r, _)] = selections.as_slice() else {
                        return Err(
                            "Для таблицы нужен один курсор или прямоугольное выделение".into()
                        );
                    };
                    if !r.is_empty()
                        && vault::table_selection(&src, r.clone(), vault::TableCopy::Range)? != *r
                    {
                        return Err("Выделите ячейки целиком или оставьте один курсор".into());
                    }
                    return self.paste_html_cells(id, &tsv, w, cx);
                }
                if paste.markdown.contains('\n') {
                    return Err("Выберите одну таблицу без сопроводительного текста".into());
                }
                let edit = vault::paste_cell_text(&src, &selections, &paste.markdown)
                    .ok_or("Проверьте границы ячеек")?;
                return self.apply_note_paste(tab.e.clone(), edit, w, cx);
            }
        }
        let edit = paste.note_edit(&src, &selections)?;
        self.apply_note_paste(tab.e.clone(), edit, w, cx)
    }

    pub(super) fn paste_html(
        &mut self,
        id: EntityId,
        fallback: Option<ClipboardItem>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let window = w.window_handle();
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id)
            .ok_or("Заметка закрыта")?;
        let editor = tab.e.clone();
        let state = editor.read(cx);
        if tab.opening
            || tab.conflict.is_some()
            || tab.picture_paste.pending()
            || !state.is_editable()
            || state.is_composing()
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return Err("Редактор недоступен для вставки".into());
        }
        let detached = tab.in_window(window);
        let path = tab.n.path.clone();
        let revision = tab.n.rev.clone();
        let session = self.vault_session.clone();
        let selections = state.selections();
        let source = state.text().clone();
        let plain = fallback.as_ref().and_then(|item| item.text());
        let automatic = fallback.is_some();
        let live = self.workspace.live;
        let table_fallback = automatic
            && live
            && (formatting::whole_rectangle(state)
                || (tab.live.in_cell(state) && plain.as_deref().is_some_and(|s| s.contains('\t'))));
        let ranges = selections
            .iter()
            .map(|(r, _)| r.clone())
            .collect::<Vec<_>>();
        let input = source.clone();
        editor.update(cx, |e, cx| e.focus(w, cx));
        let clipboard_seq = sequence();
        let job = cx.background_executor().spawn(async move {
            let Some(html) = clipboard_html(plain.as_deref()) else {
                return Err("В буфере обмена нет HTML до 1 МиБ".to_owned());
            };
            if sequence() != clipboard_seq {
                return Err("Буфер обмена изменился. Повторите вставку".into());
            }
            let paste = vault::web::html_to_markdown(&html)?;
            if automatic
                && (!paste.formatted
                    || (table_fallback && paste.table_tsv.is_none())
                    || (!table_fallback
                        && !vault::markdown_pair_positions(input.to_string(), &ranges)))
            {
                return Ok(None);
            }
            Ok(Some(paste))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |desk, cx| {
                    let Some(tab) = desk.tabs.iter().find(|t| t.e == editor) else {
                        return;
                    };
                    let state = editor.read(cx);
                    let active = if detached {
                        tab.in_window(window) && popout::selected_editor(desk, w, cx, id)
                    } else {
                        tab.popout.is_none()
                            && desk.tabs.get(desk.active).is_some_and(|t| t.e == editor)
                            && !desk.preview()
                            && !desk.special_view()
                            && desk.graph.is_none()
                    };
                    let valid = active
                        && Arc::ptr_eq(&session, &desk.vault_session)
                        && !desk.mcp_dialog_open()
                        && !tab.opening
                        && tab.conflict.is_none()
                        && !tab.picture_paste.pending()
                        && tab.n.path == path
                        && tab.n.rev == revision
                        && (!automatic
                            || (desk.workspace.convert_html() && desk.workspace.live == live))
                        && state.focus_handle(cx).is_focused(w)
                        && state.is_editable()
                        && !state.is_composing()
                        && state.selections() == selections
                        && ropey::extra::esoterica::ropes_are_instances(state.text(), &source)
                        && !desk.v.changed(&path, &revision);
                    if !valid {
                        desk.status = "Место вставки изменилось. Повторите вставку".into();
                    } else if let Ok(Some(paste)) = result {
                        if let Err(message) = desk.apply_html_paste(id, paste, w, cx) {
                            desk.status = message;
                        }
                    } else if let Some(item) = fallback {
                        if table_fallback && let Some(text) = item.text() {
                            if let Err(message) = desk.paste_html_cells(id, &text, w, cx) {
                                desk.status = message;
                            }
                        } else {
                            editor.update(cx, |e, cx| e.insert_clipboard(item, w, cx));
                        }
                    } else if let Err(message) = result {
                        desk.status = message;
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Ok(())
    }
}
