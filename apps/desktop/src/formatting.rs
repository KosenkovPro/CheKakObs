use super::*;

enum MarkdownEdit<'a> {
    Command(&'a Cmd),
    Toggle(usize),
    Drag(usize, vault::TableAction),
    Paste(&'a str),
}
impl Desk {
    pub(super) fn note_paste(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.preview() || self.special_view() || self.graph.is_some() || self.review.is_some() {
            return false;
        }
        let Some(t) = self.tabs.get(self.active) else {
            return false;
        };
        let e = t.e.read(cx);
        if !e.focus_handle(cx).is_focused(w) || e.is_composing() || e.selections().len() != 1 {
            return false;
        }
        let Some(item) = live_table::clipboard(cx) else {
            return false;
        };
        if let [ClipboardEntry::Image(_)] = item.entries() {
            if let Some(ClipboardEntry::Image(image)) = item.into_entries().next() {
                self.paste_picture(image.bytes, w, cx);
            }
            return true;
        }
        if !self.workspace.live || !t.live.in_cell(t.e.read(cx)) {
            return false;
        }
        let Some(text) = item.text().filter(|s| s.contains('\t')) else {
            return false;
        };
        if let Err(message) = self.edit_markdown(t.e.entity_id(), MarkdownEdit::Paste(&text), w, cx)
        {
            self.status = message;
            cx.notify();
        }
        true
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
        let edit = match command {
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
            MarkdownEdit::Command(Cmd::Format(style)) => {
                vault::toggle_format(&src, &ranges, *style)?
            }
            MarkdownEdit::Command(Cmd::Table(action)) => vault::edit_table(&src, &ranges, *action)?,
            MarkdownEdit::Command(Cmd::Lines(style)) => vault::format_lines(&src, &ranges, *style)?,
            _ => return Err("Нет команды оформления".into()),
        };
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
        self.preview_draft(&editor, cx);
        self.status = if matches!(command, MarkdownEdit::Toggle(_)) {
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
