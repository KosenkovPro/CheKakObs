use super::*;

const LINE_CLIP: &str = "CheKakObs/lines/v1";

fn write_lines(text: String, cx: &mut App) {
    live_table::write_clipboard(
        ClipboardItem::new_string_with_metadata(text, LINE_CLIP.to_owned()),
        cx,
    );
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum RangeKey {
    Copy,
    Cut,
    Clear,
}

pub(super) fn whole_rectangle(e: &EditorState) -> bool {
    let sel = e.selected_range();
    if sel.is_empty() || e.selections().len() != 1 {
        return false;
    }
    let src = e.value();
    let Some(text) = src.get(sel.clone()) else {
        return false;
    };
    if !text.contains(['|', '\n']) {
        return false;
    }
    vault::is_cell_rectangle(&src, sel)
}

pub(super) fn markdown_body(
    text: &gpui_component::input::Rope,
    ranges: &[std::ops::Range<usize>],
) -> bool {
    vault::markdown_pair_positions(text.to_string(), ranges)
}

fn markdown_selection_pair(
    text: &gpui_component::input::Rope,
    start: usize,
    open: char,
) -> Option<char> {
    if matches!(open, '*' | '_' | '~' | '=') {
        return Some(open);
    }
    selection_pair(text, start, open)
}

pub(super) fn surround_policy(
    p: &vault::Workspace,
) -> Option<fn(&gpui_component::input::Rope, usize, char) -> Option<char>> {
    if !p.auto_surround {
        None
    } else if p.pair_markdown() {
        Some(markdown_selection_pair)
    } else {
        Some(selection_pair)
    }
}

pub(super) fn selection_pair(
    text: &gpui_component::input::Rope,
    start: usize,
    open: char,
) -> Option<char> {
    let close = match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '«' => '»',
        '"' | '\'' | '`' => open,
        _ => return None,
    };
    if text.chars().take(3).eq("---".chars()) {
        vault::check_body_position(&text.to_string(), start).ok()?;
    }
    Some(close)
}

enum MarkdownEdit<'a> {
    Command(&'a Cmd),
    Toggle(usize),
    Grip(&'a std::ops::Range<usize>, bool, &'a Cmd),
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
        let smart_lists = self.workspace.smart_lists_enabled();
        if !smart_lists && !matches!(key, vault::ListKey::Enter | vault::ListKey::Continue | vault::ListKey::Backspace) {
            return false;
        }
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
        // Let GPUI expand the generated fence before list continuation,
        // including inside a blockquote.
        if key == vault::ListKey::Enter && state.can_split_markdown_fence() {
            return false;
        }
        let selections = state.selections();
        let text = state.text();
        // Keep ordinary paragraphs on GPUI's fast path, including long lines.
        use ropey::LineType;
        for (r, _) in &selections {
            let row = text.byte_to_line_idx(r.start, LineType::LF);
            let start = text.line_to_byte_idx(row, LineType::LF);
            if !smart_lists && text.slice(start..).chars().find(|c| !matches!(c, ' ' | '\t')) != Some('>') {
                return false;
            }
            if key == vault::ListKey::Backspace {
                if !r.is_empty()
                    || start == r.start
                    || !text.slice(start..r.start).chars().all(|c| {
                        matches!(
                            c,
                            ' ' | '\t' | '>' | '-' | '*' | '+' | '0'
                                ..='9' | '.' | ')' | '[' | ']' | 'x' | 'X'
                        )
                    })
                {
                    return false;
                }
            }
            if matches!(key, vault::ListKey::Enter | vault::ListKey::Continue)
                && matches!(text.slice(start..).chars().next(), Some(' ' | '\t'))
            {
                continue;
            }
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
        let Some(edit) = vault::list_key_edit(
            &src,
            &selections,
            key,
            self.workspace.indent as usize,
            self.workspace.hard_tabs,
            smart_lists,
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

    pub(super) fn table_enter(
        &mut self,
        shift: bool,
        detached: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<bool> {
        if !self.workspace.live || self.review.is_some() || self.move_progress.is_some() {
            return Ok(false);
        }
        let tab = if detached {
            self.window_tab(w.window_handle())
        } else {
            if self.preview() || self.special_view() || self.graph.is_some() {
                return Ok(false);
            }
            self.tabs.get(self.active)
        };
        let Some(t) = tab else {
            return Ok(false);
        };
        let e = t.e.read(cx);
        if !e.focus_handle(cx).is_focused(w)
            || !e.is_editable()
            || e.is_composing()
            || e.selections().len() != 1
            || !t.live.in_cell(e)
        {
            return Ok(false);
        }
        let action = if shift {
            vault::TableAction::CellBreak
        } else {
            vault::TableAction::NextCellDown
        };
        self.format_note(t.e.entity_id(), &Cmd::Table(action), w, cx)?;
        Ok(true)
    }

    pub(super) fn range_key(
        &mut self,
        key: RangeKey,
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
        if !e.focus_handle(cx).is_focused(w) || e.is_composing() {
            return Ok(false);
        }
        if key != RangeKey::Clear && e.selections().iter().all(|(r, _)| r.is_empty()) {
            self.edit_markdown(
                t.e.entity_id(),
                MarkdownEdit::Command(&Cmd::LineClipboard(key == RangeKey::Cut)),
                w,
                cx,
            )?;
            return Ok(true);
        }
        if !self.workspace.live || !whole_rectangle(e) {
            return Ok(false);
        }
        let clip = if key != RangeKey::Clear {
            Some(vault::copy_cells(&e.value(), e.selected_range())?)
        } else {
            None
        };
        if key != RangeKey::Copy {
            self.edit_markdown(
                t.e.entity_id(),
                MarkdownEdit::Command(&Cmd::Cells(live_table::Cells::ClearContents)),
                w,
                cx,
            )?;
        }
        if let Some(text) = clip {
            live_table::write_cells(text, cx);
        }
        Ok(true)
    }
    pub(super) fn main_range_key(&mut self, key: RangeKey, w: &mut Window, cx: &mut Context<Self>) {
        match self.range_key(key, false, w, cx) {
            Ok(false) => return,
            Err(message) => {
                self.status = message;
                cx.notify();
            }
            Ok(true) => {}
        }
        cx.stop_propagation();
        w.prevent_default();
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
        let rectangle = self.workspace.live && whole_rectangle(e);
        let rich = ranges.len() == 1 && self.workspace.convert_html()
            && item.metadata().is_none()
            && content.as_ref().is_some_and(|s| !s.is_empty() && s.len() <= 1_048_576)
            && paste_html::available();
        // Keep the original table paste route if native HTML lookup fails.
        if rich && (rectangle || (self.workspace.live && t.live.in_cell(e)
            && content.as_deref().is_some_and(|s| s.contains(['\t','\n','\r']))))
        {
            self.paste_html(t.e.entity_id(), Some(item), w, cx)?;
            return Ok(true);
        }
        // Preserve the shape of copied rows even for one column or one empty cell.
        if self.workspace.live
            && (rectangle
                || (item.metadata().map(String::as_str) == Some(live_table::TABLE_CLIP)
                    && t.live.in_cell(e)))
            && let Some(text) = content.as_deref()
        {
            self.edit_markdown(t.e.entity_id(), MarkdownEdit::Paste(text), w, cx)?;
            return Ok(true);
        }
        if item.metadata().map(String::as_str) == Some(LINE_CLIP)
            && ranges.iter().all(|(range, _)| range.is_empty())
            && let Some(text) = content.as_deref()
        {
            self.paste_note_lines(t.e.entity_id(), text, w, cx)?;
            return Ok(true);
        }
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
            if self.v.changed(&t.n.path, &t.n.rev) {
                return Err("Заметка изменилась. Проверьте её перед вставкой".into());
            }
            self.apply_note_paste(t.e.clone(), edit, w, cx)?;
            return Ok(true);
        }
        if let [ClipboardEntry::Image(_)] = item.entries() {
            self.paste_picture(t.e.entity_id(), Some(item), w, cx)?;
            return Ok(true);
        }
        if ranges.len() != 1 {
            return Ok(false);
        }
        if rich {
            self.paste_html(t.e.entity_id(), Some(item), w, cx)?;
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
    pub(super) fn table_grip_action(
        &mut self,
        id: EntityId,
        span: &std::ops::Range<usize>,
        reversed: bool,
        action: &Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.edit_markdown(id, MarkdownEdit::Grip(span, reversed, action), w, cx)
    }
    pub(super) fn paste_html_cells(
        &mut self,
        id: EntityId,
        tsv: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.edit_markdown(id, MarkdownEdit::Paste(tsv), w, cx)
    }

    pub(super) fn apply_note_paste(
        &mut self,
        editor: Entity<EditorState>,
        edit: vault::FormatEdit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let changed = editor.update(cx, |state, cx| -> vault::Result<bool> {
            if state.is_composing() || !state.is_editable() {
                return Err("Редактор недоступен для вставки".into());
            }
            let src = state.value();
            let changed = src.get(edit.range.clone()) != Some(edit.text.as_str());
            if changed && !edit.body_only(&src) {
                return Err("Вставка затрагивает свойства заметки".into());
            }
            state.focus(w, cx);
            if !changed {
                state.set_selections(edit.selections, cx);
            } else if !state.replace_exact_selection_edit(edit.range, edit.text, edit.selections, w, cx) {
                return Err("Редактор отклонил вставку".into());
            }
            Ok(changed)
        })?;
        if changed {
            self.preview_draft(&editor, cx);
            self.checkpoint(cx);
            self.status = "Вставлено · Ctrl+Z для отмены".into();
        } else {
            self.status = "Текст не изменился".into();
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn paste_note_lines(
        &mut self,
        id: EntityId,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let tab = self.tabs.iter().find(|t| t.e.entity_id() == id).ok_or("Заметка закрыта")?;
        let state = tab.e.read(cx);
        if tab.opening
            || tab.conflict.is_some()
            || tab.picture_paste.pending()
            || !state.is_editable()
            || state.is_composing()
            || self.v.changed(&tab.n.path, &tab.n.rev)
        {
            return Err("Заметка изменилась или недоступна для вставки".into());
        }
        let edit = vault::paste_lines(&state.value(), &state.selections(), text)?;
        self.apply_note_paste(tab.e.clone(), edit, w, cx)
    }

    pub(super) fn paste_note_text(
        &mut self,
        id: EntityId,
        text: &str,
        as_link: bool,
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
            || !state.is_editable()
            || state.is_composing()
            || self.v.changed(&tab.n.path, &tab.n.rev)
        {
            return Err("Заметка изменилась или недоступна для вставки".into());
        }
        let edit = vault::paste_note_text(&state.value(), &state.selections(), text, as_link)?;
        self.apply_note_paste(tab.e.clone(), edit, w, cx)
    }

    pub(super) fn format_note(
        &mut self,
        id: EntityId,
        command: &Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if matches!(command, Cmd::Cells(live_table::Cells::ChooseSize)) {
            return self.choose_table_size(id, w, cx);
        }
        if matches!(command, Cmd::PastePicture) {
            let item = live_table::clipboard(cx);
            return self.paste_picture(id, item, w, cx);
        }
        if let Cmd::LocalLinkHistory(undo) = command {
            return self.local_link_history(id, *undo, w, cx);
        }
        if matches!(command, Cmd::PasteLines) {
            let text = live_table::read_cells(cx).ok_or("В буфере обмена нет текста")?;
            return self.paste_note_lines(id, &text, w, cx);
        }
        if matches!(command, Cmd::PasteHtml) {
            return self.paste_html(id, None, w, cx);
        }
        if let Cmd::PasteText(as_link) = command {
            let text = live_table::clipboard(cx)
                .and_then(|item| item.text())
                .ok_or("В буфере обмена нет текста")?;
            return self.paste_note_text(id, &text, *as_link, w, cx);
        }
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
        self.edit_markdown_at(id, command, None, w, cx)
    }

    pub(crate) fn format_outline_heading(
        &mut self,
        id: EntityId,
        row: usize,
        style: vault::LineStyle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.edit_markdown_at(
            id,
            MarkdownEdit::Command(&Cmd::Lines(style)),
            Some(row),
            w,
            cx,
        )
    }

    pub(crate) fn outline_section(
        &mut self,
        id: EntityId,
        row: usize,
        action: vault::SectionAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.edit_markdown_at(id, MarkdownEdit::Command(&Cmd::Section(action)), Some(row), w, cx)
    }

    fn edit_markdown_at(
        &mut self,
        id: EntityId,
        command: MarkdownEdit<'_>,
        heading: Option<usize>,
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
        if let MarkdownEdit::Command(cmd @ (Cmd::CopyCodeBlock | Cmd::SelectCodeBlock | Cmd::CopySection
            | Cmd::Occurrence(_) | Cmd::CursorVertical(_) | Cmd::CycleCursor(_))) = command {
            if tab.opening || cx.has_active_drag() || tab.picture_paste.pending()
                || state.context_menu_capabilities().is_masked()
            {
                return Err("Дождитесь завершения операции в редакторе".into());
            }
            self.status = editor_menu::readonly_action(&editor, cmd, self.appearance.language, w, cx)?;
            cx.notify();
            return Ok(());
        }
        if let MarkdownEdit::Command(Cmd::Surround(open)) = command {
            if tab.opening
                || whole_rectangle(state)
                || !editor.update(cx, |state, cx| {
                    if !state.surround_selections(*open, selection_pair, w, cx) {
                        return false;
                    }
                    state.focus(w, cx);
                    true
                })
            {
                return Err(
                    "Выберите позицию в теле заметки вне прямоугольного диапазона таблицы".into(),
                );
            }
            self.preview_draft(&editor, cx);
            self.checkpoint(cx);
            self.status = "Парные символы добавлены".into();
            cx.notify();
            return Ok(());
        }
        let table = matches!(
            command,
            MarkdownEdit::Grip(..)
                | MarkdownEdit::Command(Cmd::Table(_) | Cmd::Cells(_))
                | MarkdownEdit::Paste(_)
        );
        if table && (tab.opening || !state.is_editable()) {
            return Err("Таблица недоступна для редактирования".into());
        }
        let src = state.value();
        let ranges = state.selections();
        let mut pending_link = None;
        let mut section_moves = None;
        let mut cut_lines = None;
        let edit = match command {
            MarkdownEdit::Command(
                cmd @ (Cmd::EditLink
                | Cmd::RemoveLink
                | Cmd::ToggleEmbed
                | Cmd::EditCaption
                | Cmd::ResizeImage(_)),
            ) => {
                if !state.is_editable() || tab.opening {
                    return Err("Заметка недоступна для редактирования".into());
                }
                let action = match cmd {
                    Cmd::EditLink => vault::LinkEdit::Edit,
                    Cmd::EditCaption => vault::LinkEdit::Caption,
                    Cmd::ToggleEmbed => vault::LinkEdit::ToggleEmbed,
                    Cmd::ResizeImage(size) => vault::LinkEdit::ImageSize(*size),
                    _ => vault::LinkEdit::Remove,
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
            MarkdownEdit::Paste(_)
            | MarkdownEdit::Command(Cmd::Cells(_))
            | MarkdownEdit::Grip(_, _, Cmd::Cells(_)) => {
                use live_table::Cells::*;
                let sel = match command {
                    MarkdownEdit::Grip(span, _, _) => span.clone(),
                    _ => {
                        let [(r, _)] = ranges.as_slice() else {
                            return Err("Выберите один диапазон".into());
                        };
                        r.clone()
                    }
                };
                match command {
                    MarkdownEdit::Command(Cmd::Cells(PasteTable)) => {
                        let text = live_table::read_cells(cx).ok_or("В буфере нет текста")?;
                        vault::table_from_tsv(&src, sel, Some(&text))?
                    }
                    MarkdownEdit::Command(Cmd::Cells(ConvertTable)) => {
                        vault::table_from_tsv(&src, sel, None)?
                    }
                    MarkdownEdit::Paste(text) => {
                        vault::replace_cells(&src, sel.clone(), Some(text))?
                    }
                    MarkdownEdit::Command(Cmd::Cells(live_table::Cells::ClearContents)) => {
                        vault::replace_cells(&src, sel.clone(), None)?
                    }
                    MarkdownEdit::Command(Cmd::Cells(scope))
                    | MarkdownEdit::Grip(_, _, Cmd::Cells(scope)) => {
                        let selecting = matches!(scope, SelectRow | SelectColumn | SelectTable);
                        let scope = match scope {
                            CopyRange => vault::TableCopy::Range,
                            CopyRow | SelectRow => vault::TableCopy::Row,
                            CopyColumn | SelectColumn => vault::TableCopy::Column,
                            CopyTable | SelectTable => vault::TableCopy::Table,
                            _ => return Err("Нет команды копирования".into()),
                        };
                        if selecting {
                            let span = vault::table_selection(&src, sel, scope)?;
                            let reversed = matches!(command, MarkdownEdit::Grip(_, true, _));
                            editor.update(cx, |state, cx| {
                                state.focus(w, cx);
                                state.set_selected_range_with_direction(span, reversed, cx);
                            });
                            w.refresh();
                            return Ok(());
                        }
                        let text = vault::copy_table_part(&src, sel, scope)?;
                        live_table::write_cells(text, cx);
                        self.status = "Диапазон скопирован".into();
                        editor.update(cx, |state, cx| state.focus(w, cx));
                        cx.notify();
                        return Ok(());
                    }
                    _ => unreachable!(),
                }
            }
            MarkdownEdit::Grip(span, _, Cmd::Table(action)) => {
                vault::edit_table(&src, &[(span.clone(), false)], *action)?
            }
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
            MarkdownEdit::Command(Cmd::LineClipboard(cut)) => {
                if tab.opening || state.context_menu_capabilities().is_masked() || cx.has_active_drag() {
                    return Err("Копирование строк сейчас недоступно".into());
                }
                if *cut && (!state.is_editable() || tab.picture_paste.pending()) {
                    return Err("Нельзя вырезать строки в этой заметке".into());
                }
                let text = vault::copy_lines(&src, &ranges)?;
                if !*cut {
                    write_lines(text, cx);
                    self.status = "Строки скопированы".into();
                    cx.notify();
                    return Ok(());
                }
                cut_lines = Some(text);
                vault::reorder_lines(&src, &ranges, vault::LineAction::DeleteLines)?
            }
            MarkdownEdit::Command(Cmd::ReorderLines(action)) => {
                if tab.opening {
                    return Err("Дождитесь открытия заметки".into());
                }
                if !state.is_editable() && *action != vault::LineAction::SelectLines {
                    return Err("Заметка доступна только для чтения".into());
                }
                vault::reorder_lines(&src, &ranges, *action)?
            }
            MarkdownEdit::Command(Cmd::Section(action)) => {
                if tab.opening || (action.changes_text() && !state.is_editable()) {
                    return Err("Редактор недоступен для этой команды".into());
                }
                let (edit, moves) = if let Some(row) = heading {
                    // Target the chosen title without changing the selections before
                    // validation. Undo must restore the original editor cursors.
                    let at = state.text().line_to_byte_idx(row, ropey::LineType::LF);
                    vault::edit_section_with_order(&src, &[(at..at, false)], *action)?
                } else {
                    vault::edit_section_with_order(&src, &ranges, *action)?
                };
                section_moves = Some(moves);
                edit
            }
            MarkdownEdit::Command(Cmd::ListEdit(key)) => {
                if !state.is_editable() || tab.opening {
                    return Err("Заметка доступна только для чтения".into());
                }
                vault::list_edit(
                    &src,
                    &ranges,
                    *key,
                    self.workspace.indent as usize,
                    self.workspace.hard_tabs,
                )
                .ok_or(match key {
                    vault::ListKey::Renumber => {
                        "Поместите курсор на пункт нумерованного списка вне комментария"
                    }
                    vault::ListKey::Backspace => {
                        "Поставьте курсор сразу после маркера списка, флажка или цитаты"
                    }
                    vault::ListKey::Enter | vault::ListKey::Continue => {
                        "Поместите курсор в пункт списка или цитату"
                    }
                    _ => "Выберите пункты списка с доступным изменением отступа",
                })?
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
            MarkdownEdit::Command(Cmd::InsertBaseBlock) => {
                if tab.opening || !state.is_editable() {
                    return Err("Редактор недоступен для этой команды".into());
                }
                vault::insert_base_block(&src, &ranges)?
            }
            MarkdownEdit::Command(Cmd::InsertQuery) => {
                if tab.opening || !state.is_editable() {
                    return Err("Редактор недоступен для этой команды".into());
                }
                vault::insert_query(&src, &ranges)?
            }
            MarkdownEdit::Command(Cmd::InsertMermaid) => {
                if tab.opening || !state.is_editable() {
                    return Err("Редактор недоступен для этой команды".into());
                }
                vault::insert_mermaid(&src, &ranges)?
            }
            MarkdownEdit::Command(Cmd::InsertMath(display)) => {
                if tab.opening || !state.is_editable() {
                    return Err("Редактор недоступен для этой команды".into());
                }
                vault::insert_math(&src, &ranges, *display)?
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
            MarkdownEdit::Command(Cmd::Table(action)) => {
                let mut target = ranges.clone();
                if matches!(
                    action,
                    vault::TableAction::CellBreak | vault::TableAction::NextCellDown
                ) && let [(sel, rev)] = target.as_mut_slice()
                    && sel.start != sel.end
                    && let Some(origin) = vault::rectangle_origin(&src, sel.clone())
                {
                    *sel = origin;
                    *rev = false;
                }
                vault::edit_table(&src, &target, *action)?
            }
            MarkdownEdit::Command(Cmd::Lines(style)) => {
                if tab.opening || !state.is_editable() {
                    return Err(self.appearance.language.text(
                        "Редактор недоступен для этой команды",
                        "The editor is unavailable for this command",
                    ).into());
                }
                if let Some(row) = heading {
                    // Submit the target as a temporary selection. Keep the
                    // editor cursors intact until the atomic replacement.
                    let at = state.text().line_to_byte_idx(row, ropey::LineType::LF);
                    vault::format_lines(&src, &[(at..at, false)], *style)?
                } else {
                    vault::format_lines(&src, &ranges, *style)?
                }
            }
            _ => return Err("Нет команды оформления".into()),
        };
        if let MarkdownEdit::Command(
            cmd @ (Cmd::ReorderLines(_)
            | Cmd::Lines(_)
            | Cmd::LineClipboard(_)
            | Cmd::Section(_)
            | Cmd::EditCaption
            | Cmd::ToggleEmbed
            | Cmd::ResizeImage(_)),
        ) = command
        {
            let select = matches!(cmd, Cmd::ReorderLines(vault::LineAction::SelectLines));
            if !select && (!edit.range.is_empty() || !edit.text.is_empty()) && !edit.body_only(&src)
            {
                return Err("Правка затрагивает свойства заметки".into());
            }
            let changed = src.get(edit.range.clone()) != Some(edit.text.as_str());
            if matches!(cmd, Cmd::Section(_)) && !changed && edit.selections[0].0.is_empty() {
                self.remember_heading_jump(id, edit.selections[0].0.start, w, cx);
            }
            editor.update(cx, |field, cx| -> vault::Result<()> {
                if field.is_composing() || field.value().as_ref() != src.as_ref() {
                    return Err("Содержимое редактора изменилось".into());
                }
                field.focus(w, cx);
                if matches!(
                    cmd,
                    Cmd::Section(_) | Cmd::LineClipboard(_) | Cmd::ReorderLines(_) | Cmd::Lines(_)
                ) {
                    if field.selections() != ranges {
                        return Err("Выделение изменилось".into());
                    }
                    if changed {
                        if !field.replace_exact_selection_edit(
                            edit.range, edit.text, edit.selections, w, cx,
                        ) {
                            return Err("Редактор отклонил правку".into());
                        }
                    } else {
                        field.set_selections(edit.selections, cx);
                    }
                    groups::reveal_selections(
                        field,
                        field.selections().iter().map(|(range, _)| range),
                        cx,
                    );
                } else {
                    if changed && !field.replace_exact_edit(edit.range, edit.text, w, cx) {
                        return Err("Редактор отклонил правку".into());
                    }
                    field.set_selections(edit.selections, cx);
                }
                Ok(())
            })?;
            if changed && let Some(text) = cut_lines {
                write_lines(text, cx);
            }
            self.status = if changed {
                if let Some(moves) = section_moves {
                    let change = outline::Transition::new(&src, &editor.read(cx).value(), moves);
                    self.record_section_change(id, change, w.window_handle());
                }
                self.preview_draft(&editor, cx);
                self.checkpoint(cx);
                match cmd {
                    Cmd::ResizeImage(vault::ImageSize::Select) => {
                        "Введите ширину или размер, например 480x320"
                    }
                    Cmd::ResizeImage(vault::ImageSize::Reset) => {
                        "Размер изображения сброшен · Ctrl+Z для отмены"
                    }
                    Cmd::ResizeImage(_) => "Размер изображения изменён · Ctrl+Z для отмены",
                    Cmd::EditCaption => "Введите подпись · Ctrl+Z для отмены",
                    Cmd::ToggleEmbed => "Отображение ссылки изменено · Ctrl+Z для отмены",
                    Cmd::Section(vault::SectionAction::MoveUp | vault::SectionAction::MoveDown) => {
                        "Порядок разделов изменён · Ctrl+Z для отмены"
                    }
                    Cmd::Section(_) => "Уровни заголовков изменены · Ctrl+Z для отмены",
                    Cmd::ReorderLines(vault::LineAction::InsertRule) => self.appearance.language.text("Горизонтальная черта вставлена", "Horizontal rule inserted"),
                    Cmd::Lines(vault::LineStyle::ClearHeading) => self.appearance.language.text("Оформление заголовков снято", "Heading formatting removed"),
                    Cmd::LineClipboard(true) => "Строки вырезаны · Ctrl+Z для отмены",
                    _ => self.appearance.language.text("Строки изменены · Ctrl+Z для отмены", "Lines changed · Undo to revert"),
                }
            } else if matches!(cmd, Cmd::Section(vault::SectionAction::SelectBody)) {
                self.appearance.language.text("Содержимое раздела выделено", "Section contents selected")
            } else if matches!(cmd, Cmd::Section(vault::SectionAction::Select)) {
                if editor.read(cx).selections().len() > 1 {
                    "Разделы выделены вместе с подразделами"
                } else {
                    "Раздел выделен вместе с подразделами"
                }
            } else if matches!(cmd, Cmd::Section(_)) {
                if editor.read(cx).selections().len() > 1 {
                    "Переход к заголовкам"
                } else {
                    "Переход к заголовку"
                }
            } else if matches!(cmd, Cmd::ResizeImage(vault::ImageSize::Select)) {
                "Введите ширину или размер, например 480x320"
            } else if matches!(cmd, Cmd::ResizeImage(_)) {
                "Размер изображения не изменился"
            } else if matches!(cmd, Cmd::EditCaption) {
                "Введите подпись ссылки или вложения"
            } else if select {
                "Строки выделены"
            } else {
                self.appearance.language.text("Строки не изменились", "Lines unchanged")
            }
            .into();
            cx.notify();
            return Ok(());
        }
        if table {
            let navigation = matches!(
                command,
                MarkdownEdit::Command(Cmd::Table(vault::TableAction::NextCellDown))
            );
            if live_table::apply_edit(&editor, &src, edit, w, cx)? {
                self.preview_draft(&editor, cx);
                self.checkpoint(cx);
                self.status = "Таблица изменена".into();
            } else if !navigation {
                self.status = "Таблица не изменилась".into();
            }
            cx.notify();
            return Ok(());
        }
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
        if matches!(
            command,
            MarkdownEdit::Command(Cmd::ListEdit(vault::ListKey::Renumber))
        ) && selection_only
        {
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
