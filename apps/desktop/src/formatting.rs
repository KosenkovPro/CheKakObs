use super::*;

enum MarkdownEdit<'a> {
    Command(&'a Cmd),
    Toggle(usize),
    Drag(usize, vault::TableAction),
    Paste(&'a str),
}
impl Desk {
    // This is a typing action. Use the same change observers and autosave
    // path as ordinary Enter, without starting a synchronous filesystem read.
    pub(super) fn list_key(
        &mut self,
        key: vault::ListKey,
        detached: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tab = if detached {
            self.window_tab(w.window_handle())
        } else {
            if self.preview()
                || self.special_view()
                || self.graph.is_some()
                || self.review.is_some()
                || self.wiki.popup.is_some()
            {
                return false;
            }
            self.tabs.get(self.active)
        };
        let Some(tab) = tab else {
            return false;
        };
        let editor = tab.e.clone();
        let state = editor.read(cx);
        if !state.focus_handle(cx).is_focused(w)
            || state.is_composing()
            || !state.is_editable()
            || tab.opening
            || tab.conflict.is_some()
        {
            return false;
        }
        let selections = state.selections();
        let text = state.text();
        // Keep ordinary paragraphs on GPUI's fast path, including long lines.
        use ropey::LineType;
        for (r, _) in &selections {
            let row = text.byte_to_line_idx(r.start, LineType::LF);
            let start = text.line_to_byte_idx(row, LineType::LF);
            if !matches!(
                text.slice(start..)
                    .chars()
                    .find(|c| !matches!(c, ' ' | '\t')),
                Some('>' | '+' | '-' | '*' | '0'..='9')
            ) {
                return false;
            }
        }
        let src = state.value();
        let Some(edit) = vault::list_edit(
            &src,
            &selections,
            key,
            self.workspace.indent as usize,
            self.workspace.hard_tabs,
        ) else {
            return false;
        };
        let range =
            text.byte_to_utf16_idx(edit.range.start)..text.byte_to_utf16_idx(edit.range.end);
        editor.update(cx, |e, cx| {
            e.replace_text_in_range(Some(range), &edit.text, w, cx);
            e.set_selections(edit.selections, cx);
        });
        true
    }

    pub(super) fn note_paste(
        &mut self,
        detached: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.try_note_paste(detached, w, cx) {
            Ok(handled) => handled,
            Err(message) => {
                self.status = message;
                cx.notify();
                true
            }
        }
    }

    pub(super) fn try_note_paste(
        &mut self,
        detached: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<bool> {
        let tab = if detached {
            self.window_tab(w.window_handle())
        } else {
            if self.preview()
                || self.special_view()
                || self.graph.is_some()
                || self.review.is_some()
            {
                return Ok(false);
            }
            self.tabs.get(self.active)
        };
        let Some(t) = tab else {
            return Ok(false);
        };
        let e = t.e.read(cx);
        if !e.focus_handle(cx).is_focused(w)
            || e.is_composing()
            || !e.is_editable()
            || t.opening
            || t.conflict.is_some()
        {
            return Ok(false);
        }
        let Some(item) = live_table::clipboard(cx) else {
            return Ok(false);
        };
        let e = t.e.read(cx);
        let ranges = e.selections();
        let content = item.text();
        let prepared = content.as_deref().and_then(|value| {
            if ranges.iter().all(|(r, _)| !r.is_empty())
                && let Some(url) = vault::web_destination(value)
                && let Ok(edit) =
                    vault::edit_link(&e.value(), &ranges, vault::LinkEdit::Paste(&url))
            {
                return Some(edit);
            }
            if value.contains('|') && !value.contains(['\n', '\r', '\t']) {
                return vault::paste_cell_text(&e.value(), &ranges, value);
            }
            None
        });
        if let Some(edit) = prepared {
            let text = e.text();
            let range =
                text.byte_to_utf16_idx(edit.range.start)..text.byte_to_utf16_idx(edit.range.end);
            let editor = t.e.clone();
            editor.update(cx, |state, cx| {
                if !edit.range.is_empty() || !edit.text.is_empty() {
                    state.replace_text_in_range(Some(range), &edit.text, w, cx);
                }
                state.set_selections(edit.selections, cx);
            });
            return Ok(true);
        }
        if ranges.len() != 1 {
            return Ok(false);
        }
        if let [ClipboardEntry::Image(_)] = item.entries() {
            if detached {
                return Ok(false);
            }
            if let Some(ClipboardEntry::Image(image)) = item.into_entries().next() {
                self.paste_picture(image.bytes, w, cx);
            }
            return Ok(true);
        }
        if !self.workspace.live || !t.live.in_cell(t.e.read(cx)) {
            return Ok(false);
        }
        let Some(text) = content.filter(|s| s.contains('\t')) else {
            return Ok(false);
        };
        self.edit_markdown(t.e.entity_id(), MarkdownEdit::Paste(&text), w, cx)?;
        Ok(true)
    }
    pub(super) fn move_table_part(
        &mut self,
        id: EntityId,
        at: usize,
        action: vault::TableAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.edit_markdown(id, MarkdownEdit::Drag(at, action), w, cx)
    }
    pub(super) fn format_note(
        &mut self,
        id: EntityId,
        command: &Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if matches!(command, Cmd::VisitFootnote) {
            return self.visit_footnote(id, w, cx);
        }
        if matches!(command, Cmd::Cells(live_table::Cells::PasteBlock)) {
            let text = live_table::read_cells(cx).ok_or("В буфере нет текста")?;
            return self.edit_markdown(id, MarkdownEdit::Paste(&text), w, cx);
        }
        self.edit_markdown(id, MarkdownEdit::Command(command), w, cx)
    }
    pub(super) fn toggle_live(
        &mut self,
        id: EntityId,
        mark: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.workspace.live {
            return Err("Live Preview выключен".into());
        }
        self.edit_markdown(id, MarkdownEdit::Toggle(mark), w, cx)
    }
    fn edit_markdown(
        &mut self,
        id: EntityId,
        command: MarkdownEdit<'_>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id)
            .ok_or("Заметка уже закрыта")?;
        if tab.conflict.is_some() || self.v.changed(&tab.n.path, &tab.n.rev) {
            return Err("Заметка изменилась. Проверьте её перед форматированием".into());
        }
        let editor = tab.e.clone();
        let state = editor.read(cx);
        if state.is_composing() {
            return Err("Завершите ввод перед форматированием".into());
        }
        let src = state.value();
        let ranges = state.selections();
        let mut pending_link = None;
        let edit = match command {
            MarkdownEdit::Command(cmd @ (Cmd::EditLink | Cmd::RemoveLink)) => {
                if !state.is_editable() || tab.opening {
                    return Err("Заметка недоступна для редактирования".into());
                }
                let action = if matches!(cmd, Cmd::EditLink) {
                    vault::LinkEdit::Edit
                } else {
                    vault::LinkEdit::Remove
                };
                vault::edit_link(&src, &ranges, action)?
            }
            MarkdownEdit::Command(Cmd::CopyBlockLink(embed)) => {
                let [(range, rev)] = ranges.as_slice() else {
                    return Err("Оставьте один курсор в блоке".into());
                };
                let row = state
                    .text()
                    .byte_to_line_idx(range.start, ropey::LineType::LF);
                let last = if range.is_empty() {
                    range.end
                } else {
                    src.floor_char_boundary(range.end - 1)
                };
                let last = state.text().byte_to_line_idx(last, ropey::LineType::LF);
                let prepared = self.v.clipboard_block(
                    &tab.n.path,
                    &src,
                    row as u32,
                    last as u32,
                    self.workspace.links.markdown,
                    *embed,
                )?;
                let Some((at, text)) = prepared.insertion else {
                    cx.write_to_clipboard(ClipboardItem::new_string(prepared.link));
                    editor.update(cx, |e, cx| e.focus(w, cx));
                    self.status = "Ссылка на блок скопирована".into();
                    cx.notify();
                    return Ok(());
                };
                if !state.is_editable() {
                    return Err("Для создания ID нужна доступная для правки заметка".into());
                }
                let adjust = |p: usize| if p <= at { p } else { p + text.len() };
                let selected = adjust(range.start)..adjust(range.end);
                pending_link = Some((prepared.link, at));
                vault::FormatEdit {
                    range: at..at,
                    text,
                    selections: vec![(selected, *rev)],
                }
            }
            MarkdownEdit::Paste(_) | MarkdownEdit::Command(Cmd::Cells(_)) => {
                let [(sel, _)] = ranges.as_slice() else {
                    return Err("Выберите один диапазон".into());
                };
                match command {
                    MarkdownEdit::Paste(text) => {
                        vault::replace_cells(&src, sel.clone(), Some(text))?
                    }
                    MarkdownEdit::Command(Cmd::Cells(live_table::Cells::ClearContents)) => {
                        vault::replace_cells(&src, sel.clone(), None)?
                    }
                    MarkdownEdit::Command(Cmd::Cells(live_table::Cells::CopyRange)) => {
                        let text = vault::copy_cells(&src, sel.clone())?;
                        live_table::write_cells(text, cx);
                        self.status = "Диапазон скопирован".into();
                        editor.update(cx, |state, cx| state.focus(w, cx));
                        cx.notify();
                        return Ok(());
                    }
                    _ => unreachable!(),
                }
            }
            MarkdownEdit::Drag(at, action) => vault::edit_table(&src, &[(at..at, false)], action)?,
            MarkdownEdit::Toggle(at) => {
                if !src
                    .get(at.saturating_sub(1)..at + 2)
                    .is_some_and(|s| matches!(s, "[ ]" | "[x]" | "[X]"))
                {
                    return Err("Положение задачи изменилось".into());
                }
                let text = match src.as_bytes().get(at) {
                    Some(b'x' | b'X') => " ",
                    Some(b' ') => "x",
                    _ => return Err("Положение задачи изменилось".into()),
                };
                vault::FormatEdit {
                    range: at..at + 1,
                    text: text.into(),
                    selections: ranges.clone(),
                }
            }
            MarkdownEdit::Command(cmd @ (Cmd::ToggleComment | Cmd::ToggleFence)) => {
                if !state.is_editable() {
                    return Err("Заметка доступна только для чтения".into());
                }
                if matches!(cmd, Cmd::ToggleComment) {
                    vault::toggle_comments(&src, &ranges)?
                } else {
                    vault::toggle_code_blocks(&src, &ranges)?
                }
            }
            MarkdownEdit::Command(Cmd::ReorderLines(action)) => {
                if !state.is_editable() {
                    return Err("Заметка доступна только для чтения".into());
                }
                vault::reorder_lines(&src, &ranges, *action)?
            }
            MarkdownEdit::Command(Cmd::RenumberList) => {
                if !state.is_editable() {
                    return Err("Заметка доступна только для чтения".into());
                }
                vault::list_edit(
                    &src,
                    &ranges,
                    vault::ListKey::Renumber,
                    self.workspace.indent as usize,
                    self.workspace.hard_tabs,
                )
                .ok_or("Поместите курсор на пункт нумерованного списка вне комментария")?
            }
            MarkdownEdit::Command(Cmd::CodeLanguage) => vault::code_language(&src, &ranges)?,
            MarkdownEdit::Command(Cmd::InsertCallout) => {
                if !state.is_editable() {
                    return Err("Заметка доступна только для чтения".into());
                }
                let [(range, _)] = ranges.as_slice() else {
                    return Err("Выберите один диапазон".into());
                };
                let (text, id) = vault::wrap_callout(&src, range.clone())?;
                vault::check_insertion(&src, range.start, &text)?;
                vault::FormatEdit {
                    range: range.clone(),
                    text,
                    selections: vec![(id, false)],
                }
            }
            MarkdownEdit::Command(Cmd::Callout(action)) => {
                if !state.is_editable() {
                    return Err("Заметка доступна только для чтения".into());
                }
                vault::edit_callouts(&src, &ranges, action)?
            }
            MarkdownEdit::Command(Cmd::InsertFootnote(inline)) => {
                if !state.is_editable() {
                    return Err("Заметка доступна только для чтения".into());
                }
                vault::insert_footnote(&src, &ranges, *inline)?
            }
            MarkdownEdit::Command(Cmd::Format(style)) => {
                vault::toggle_format(&src, &ranges, *style)?
            }
            MarkdownEdit::Command(Cmd::Table(action)) => vault::edit_table(&src, &ranges, *action)?,
            MarkdownEdit::Command(Cmd::Lines(style)) => vault::format_lines(&src, &ranges, *style)?,
            _ => return Err("Нет команды оформления".into()),
        };
        let selection_only = edit.range.is_empty() && edit.text.is_empty();
        editor.update(cx, |state, cx| {
            state.focus(w, cx);
            // History records the active selection before replacement. The
            // changed Markdown prefixes can lie outside that selection.
            state.set_selections(ranges, cx);
            let start = src[..edit.range.start].encode_utf16().count();
            let end = start + src[edit.range].encode_utf16().count();
            if start != end || !edit.text.is_empty() {
                state.replace_text_in_range(Some(start..end), &edit.text, w, cx);
            }
            state.set_selections(edit.selections, cx);
        });
        if matches!(command, MarkdownEdit::Command(Cmd::EditLink)) && selection_only {
            self.status = match editor.read(cx).selections().as_slice() {
                [(address, _)] if src.contains("]:") => vault::definition_use_count(&src, address)
                    .map(|n| {
                        format!("Общий адрес · ссылок в заметке: {n} · изменение затронет все")
                    })
                    .unwrap_or_else(|| "Введите новый адрес ссылки".into()),
                _ => "Введите новый адрес ссылки".into(),
            };
            cx.notify();
            return Ok(());
        }
        if matches!(command, MarkdownEdit::Command(Cmd::RenumberList)) && selection_only {
            self.status = "Нумерация уже последовательная".into();
            cx.notify();
            return Ok(());
        }
        if matches!(command, MarkdownEdit::Command(Cmd::CodeLanguage)) {
            self.status = "Введите язык блока кода".into();
            cx.notify();
            return Ok(());
        }
        if matches!(command, MarkdownEdit::Command(Cmd::Callout(_))) && selection_only {
            self.status = if matches!(command, MarkdownEdit::Command(Cmd::Callout("select"))) {
                "Введите тип выноски"
            } else {
                "Выноска уже оформлена"
            }
            .into();
            cx.notify();
            return Ok(());
        }
        self.preview_draft(&editor, cx);
        self.status = if let Some((link, at)) = pending_link {
            let value = editor.read(cx).value();
            if value.len() != src.len() + edit.text.len()
                || value.get(at..at + edit.text.len()) != Some(edit.text.as_str())
                || !value.starts_with(&src[..at])
                || !value.ends_with(&src[at..])
            {
                return Err("Не удалось подтвердить вставку ID. Ссылка не скопирована".into());
            }
            cx.write_to_clipboard(ClipboardItem::new_string(link));
            "Ссылка скопирована · Ctrl+Z отменит добавление ID"
        } else if matches!(command, MarkdownEdit::Toggle(_)) {
            "Задача изменена · Ctrl+Z для отмены"
        } else {
            "Форматирование · Ctrl+Z для отмены"
        }
        .into();
        self.checkpoint(cx);
        cx.notify();
        Ok(())
    }
}
