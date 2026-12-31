use super::*;

#[derive(Default)]
pub(super) struct PasteState {
    pub(super) sequence: u64,
    task: std::sync::Weak<()>,
    outcome: Option<&'static str>,
}

impl PasteState {
    pub(crate) fn begin(&mut self) -> Arc<()> {
        let ticket = Arc::new(());
        self.sequence = self.sequence.wrapping_add(1);
        self.task = Arc::downgrade(&ticket);
        self.outcome = None;
        ticket
    }

    pub(crate) fn owns(&self, ticket: &Arc<()>) -> bool {
        self.outcome.is_none() && self.task.ptr_eq(&Arc::downgrade(ticket))
    }

    pub(crate) fn finish(&mut self, ticket: &Arc<()>, outcome: &'static str) {
        if self.owns(ticket) {
            self.outcome = Some(outcome);
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.outcome.is_none() && self.task.strong_count() > 0
    }

    pub(super) fn snapshot(&self) -> serde_json::Value {
        let state = self.outcome.unwrap_or_else(|| {
            if self.pending() {
                "pending"
            } else if self.sequence == 0 {
                "idle"
            } else {
                "cancelled"
            }
        });
        serde_json::json!({"sequence":self.sequence,"state":state})
    }
}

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

pub(crate) fn sequence() -> u32 {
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

pub(crate) fn rich_table(item: Option<&ClipboardItem>, plain: Option<&str>) -> bool {
    item.is_none_or(|i| i.metadata().is_none())
        && plain.is_none_or(|s| s.len() <= 1_048_576)
        && available()
}

// Native clipboard providers can offer HTML without a plain-text flavor.
// Never divert an image, a file drop, or an app-authored empty cell on Ctrl+V.
pub(crate) fn html_only(item: Option<&ClipboardItem>) -> bool {
    item.is_none_or(|i| {
        i.metadata().is_none()
            && i.entries()
                .iter()
                .all(|e| matches!(e, ClipboardEntry::String(_)))
            && i.text().is_none_or(|s| s.is_empty())
    }) && available()
}

pub(crate) fn read_html(plain: Option<&str>, seq: u32) -> vault::Result<vault::web::HtmlPaste> {
    let html = clipboard_html(plain).ok_or("В буфере обмена нет HTML до 1 МиБ")?;
    if sequence() != seq {
        return Err("Буфер обмена изменился. Повторите вставку".into());
    }
    vault::web::html_to_markdown(&html)
}

pub(crate) fn table_text(
    paste: vault::Result<Option<vault::web::HtmlPaste>>,
    plain: Option<String>,
) -> vault::Result<String> {
    let fallback = plain.filter(|s| !s.is_empty());
    match paste {
        Ok(value) => value
            .filter(|p| p.formatted)
            .and_then(|p| p.table_tsv)
            .or(fallback)
            .ok_or_else(|| {
                "Для вставки нужна одна HTML-таблица без сопроводительного текста".into()
            }),
        Err(message) => fallback.ok_or(message),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Explicit,
    Automatic,
    Table(live_table::Cells),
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
                let edit = vault::paste_live_cells(
                    &src,
                    &selections,
                    vault::CellPaste::Repeat(&paste.markdown),
                )?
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
        protected: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let mode = if fallback.is_some() {
            Mode::Automatic
        } else {
            Mode::Explicit
        };
        self.paste_html_mode(id, fallback, protected, mode, w, cx)
    }

    pub(super) fn paste_html_mode(
        &mut self,
        id: EntityId,
        fallback: Option<ClipboardItem>,
        protected: bool,
        mode: Mode,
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
        let automatic = !matches!(mode, Mode::Explicit);
        let table_mode = match mode {
            Mode::Table(op) => Some(op),
            _ => None,
        };
        let live = self.note_live(tab);
        let cell_fallback = automatic && live && tab.live.in_cell(state);
        let table_fallback = table_mode.is_some()
            || automatic
                && live
                && (formatting::whole_rectangle(state)
                    || (cell_fallback && plain.as_deref().is_some_and(|s| s.contains('\t'))));
        let ranges = selections
            .iter()
            .map(|(r, _)| r.clone())
            .collect::<Vec<_>>();
        let input = source.clone();
        editor.update(cx, |e, cx| e.focus(w, cx));
        let paste = &mut self
            .tabs
            .iter_mut()
            .find(|t| t.e == editor)
            .ok_or("Заметка закрыта")?
            .html_paste;
        let ticket = paste.begin();
        let selection_epoch = editor.read(cx).selection_epoch();
        let clipboard_seq = sequence();
        let job = cx.background_executor().spawn(async move {
            let paste = read_html(plain.as_deref().filter(|s| !s.is_empty()), clipboard_seq)?;
            // No text fallback is available for an HTML-only clipboard. Reject
            // automatic conversion outside prose instead of inserting raw markup.
            if automatic && plain.is_none() && !table_fallback && !paste.formatted {
                return Err("В буфере обмена нет форматированного фрагмента".to_owned());
            }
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
                    if !tab.html_paste.owns(&ticket) {
                        return;
                    }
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
                            || (desk.workspace.convert_html() && desk.note_live(tab) == live))
                        && state.focus_handle(cx).is_focused(w)
                        && state.is_editable()
                        && !state.is_composing()
                        && state.selection_epoch() == selection_epoch
                        && state.selections() == selections
                        && ropey::extra::esoterica::ropes_are_instances(state.text(), &source)
                        && !desk.v.changed(&path, &revision);
                    let outcome = if !valid {
                        desk.status = "Место вставки изменилось. Повторите вставку".into();
                        "cancelled"
                    } else {
                        let applied = match (result, fallback) {
                            (result, item) if table_mode.is_some() => {
                                table_text(result, item.and_then(|i| i.text()))
                                    .and_then(|tsv| match table_mode {
                                        Some(live_table::Cells::PasteBlock) => {
                                            desk.paste_html_cells(id, &tsv, w, cx)
                                        }
                                        Some(live_table::Cells::PasteTransposed) => {
                                            desk.paste_transposed_cells(id, &tsv, w, cx)
                                        }
                                        _ => desk.repeat_table_cells(id, &tsv, w, cx),
                                    })
                                    .map(|_| "table")
                            }
                            (Ok(Some(paste)), _) => {
                                desk.apply_html_paste(id, paste, w, cx).map(|_| "inserted")
                            }
                            (_, Some(item)) if table_fallback => item
                                .text()
                                .ok_or_else(|| "Нет текста таблицы".to_owned())
                                .and_then(|text| desk.paste_html_cells(id, &text, w, cx))
                                .map(|_| "table"),
                            (_, Some(item)) if protected || cell_fallback => item
                                .text()
                                .ok_or_else(|| "Нет текста".to_owned())
                                .and_then(|text| desk.paste_note_text(id, &text, false, w, cx))
                                .map(|_| "plain"),
                            (_, Some(item)) => {
                                editor.update(cx, |e, cx| e.insert_clipboard(item, w, cx));
                                Ok("plain")
                            }
                            (Err(message), None) => Err(message),
                            (Ok(None), None) => {
                                Err("Автоматическая вставка HTML здесь недоступна".into())
                            }
                        };
                        applied.unwrap_or_else(|message| {
                            desk.status = message;
                            "failed"
                        })
                    };
                    if let Some(tab) = desk.tabs.iter_mut().find(|t| t.e == editor) {
                        tab.html_paste.finish(&ticket, outcome);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_single_html_table_replaces_the_clipboard_text() {
        let html = "<table><tr><th>A</th><th>B</th></tr><tr><td>Л</td><td>Ю</td></tr></table>";
        let converted = vault::web::html_to_markdown(html).unwrap();
        let data = table_text(Ok(Some(converted)), None).unwrap();
        assert_eq!(data.lines().collect::<Vec<_>>(), ["A\tB", "Л\tЮ"]);
        let mixed = vault::web::html_to_markdown(&format!("<p>Extra</p>{html}")).unwrap();
        assert_eq!(
            table_text(Ok(Some(mixed)), Some("original".into())).unwrap(),
            "original"
        );
        assert_eq!(
            table_text(Ok(None), Some("original".into())).unwrap(),
            "original"
        );
        let mixed = vault::web::html_to_markdown(&format!("<p>Extra</p>{html}")).unwrap();
        assert!(table_text(Ok(Some(mixed)), None).is_err());
        assert!(table_text(Ok(None), Some(String::new())).is_err());
        assert!(table_text(Err("changed".into()), None).is_err());
        assert_eq!(
            table_text(Err("changed".into()), Some("captured".into())).unwrap(),
            "captured"
        );
    }

    #[test]
    fn paste_ticket_cannot_finish_a_newer_request() {
        let mut state = PasteState::default();
        let old = state.begin();
        let next = state.begin();
        state.finish(&old, "table");
        assert!(state.owns(&next));
        assert!(state.pending());
        drop(next);
        assert_eq!(state.snapshot()["state"], "cancelled");
        let last = state.begin();
        state.finish(&last, "table");
        assert_eq!(state.snapshot()["state"], "table");
        assert!(!state.pending());
    }
}
