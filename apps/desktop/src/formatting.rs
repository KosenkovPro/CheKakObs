type PairMatcher = fn(&gpui_component::input::Rope, usize, char) -> Option<char>;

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

pub(super) fn selected_clipboard(
    state: &EditorState,
    live: bool,
    cx: &App,
) -> vault::Result<ClipboardItem> {
    if state.is_composing() || cx.has_active_drag() || !state.is_copyable() {
        return Err("Выделите текст и завершите ввод".into());
    }
    if live && whole_rectangle(state) {
        return vault::copy_cells(&state.value(), state.selected_range())
            .map(live_table::table_clip);
    }
    state
        .copyable_selection_item()
        .ok_or_else(|| "Выделение недоступно".into())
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

pub(super) fn surround_policy(p: &vault::Workspace) -> Option<PairMatcher> {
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
    Repeat(&'a str),
    Transposed(&'a str),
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
        if !smart_lists
            && !matches!(
                key,
                vault::ListKey::Enter | vault::ListKey::Continue | vault::ListKey::Backspace
            )
        {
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
            if !smart_lists
                && text
                    .slice(start..)
                    .chars()
                    .find(|c| !matches!(c, ' ' | '\t'))
                    != Some('>')
            {
                return false;
            }
            if key == vault::ListKey::Backspace
                && (!r.is_empty()
                    || start == r.start
                    || !text.slice(start..r.start).chars().all(|c| {
                        matches!(
                            c,
                            ' ' | '\t' | '>' | '-' | '*' | '+' | '0'
                                ..='9' | '.' | ')' | '[' | ']' | 'x' | 'X'
                        )
                    }))
            {
                return false;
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
        // The list prefix may lie outside the current selection. Record both
        // sets of carets as part of the same undo step as the structural edit.
        editor.update(cx, |e, cx| {
            e.replace_exact_selection_edit(edit.range, edit.text, edit.selections, w, cx)
        })
    }

    pub(super) fn table_enter(
        &mut self,
        shift: bool,
        detached: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<bool> {
        if self.review.is_some() || self.move_progress.is_some() {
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
        if !self.note_live(t)
            || !e.focus_handle(cx).is_focused(w)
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
        if !self.note_live(t) || !whole_rectangle(e) {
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
        let id = t.e.entity_id();
        if self.workspace.vim_mode && self.paste_ex(id, cx) {
            return Ok(true);
        }
        // A clipboard file list is only accepted on the native paste path.
        // Never interpret plain text, HTML or a remote paste request as local paths.
        let item = live_table::clipboard(cx);
        // Finder can supply a plain-text representation alongside the files.
        if let Some(files) = item.as_ref().and_then(|item| {
            item.entries().iter().find_map(|entry| match entry {
                ClipboardEntry::ExternalPaths(files) => Some(files.paths()),
                _ => None,
            })
        }) {
            self.start_attachment(
                id,
                paste_picture::Source::ClipboardFiles(files.to_vec()),
                None,
                w,
                cx,
            )?;
            return Ok(true);
        }
        if self.try_html_only(id, item.as_ref(), w, cx)? {
            return Ok(true);
        }
        let Some(item) = item else { return Ok(false) };
        self.route_clipboard(id, item, false, w, cx)
    }

    fn try_html_only(
        &mut self,
        id: EntityId,
        item: Option<&ClipboardItem>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<bool> {
        if !self.workspace.convert_html() || !paste_html::html_only(item) {
            return Ok(false);
        }
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id)
            .ok_or("Заметка закрыта")?;
        let state = tab.e.read(cx);
        if state.selections().len() != 1 {
            return Ok(false);
        }
        let mode = if tab.live.in_cell(state) {
            let span = state.selected_range();
            if !span.is_empty()
                && vault::table_selection(&state.value(), span.clone(), vault::TableCopy::Range)?
                    != span
            {
                return Err("Выделите ячейки целиком или оставьте один курсор".into());
            }
            paste_html::Mode::Table(live_table::Cells::PasteBlock)
        } else {
            paste_html::Mode::Automatic
        };
        self.paste_html_mode(id, None, true, mode, w, cx)?;
        Ok(true)
    }

    fn route_clipboard(
        &mut self,
        id: EntityId,
        item: ClipboardItem,
        explicit: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<bool> {
        let t = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id)
            .ok_or("Заметка закрыта")?;
        let e = t.e.read(cx);
        let ranges = e.selections();
        if let Some(parts) = EditorState::clipboard_fragments(&item, ranges.len()) {
            let fragments = parts.iter().map(String::as_str).collect::<Vec<_>>();
            self.paste_note_fragments(t.e.entity_id(), &fragments, w, cx)?;
            return Ok(true);
        }
        let content = item.text();
        let rectangle = self.note_live(t) && whole_rectangle(e);
        let rich = ranges.len() == 1
            && self.workspace.convert_html()
            && item.metadata().is_none()
            && content
                .as_ref()
                .is_some_and(|s| !s.is_empty() && s.len() <= 1_048_576)
            && paste_html::available();
        // Keep the original table paste route if native HTML lookup fails.
        if rich
            && (rectangle
                || (self.note_live(t)
                    && t.live.in_cell(e)
                    && content
                        .as_deref()
                        .is_some_and(|s| s.contains(['\t', '\n', '\r']))))
        {
            self.paste_html(t.e.entity_id(), Some(item), explicit, w, cx)?;
            return Ok(true);
        }
        // Preserve the shape of copied rows even for one column or one empty cell.
        if self.note_live(t)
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
            None
        });
        let prepared = if prepared.is_none()
            && self.note_live(t)
            && let Some(value) = content.as_deref()
            && (ranges.len() > 1
                || (!value.contains('\t') && (!rich || value.contains('|')) && t.live.in_cell(e)))
        {
            vault::paste_live_cells(&e.value(), &ranges, vault::CellPaste::Clipboard(value))?
        } else {
            prepared
        };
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
            self.paste_html(t.e.entity_id(), Some(item), explicit, w, cx)?;
            return Ok(true);
        }
        if !self.note_live(t) || !t.live.in_cell(t.e.read(cx)) {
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
    pub(super) fn repeat_table_cells(
        &mut self,
        id: EntityId,
        tsv: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.edit_markdown(id, MarkdownEdit::Repeat(tsv), w, cx)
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
            } else if !state.replace_exact_selection_edit(
                edit.range,
                edit.text,
                edit.selections,
                w,
                cx,
            ) {
                return Err("Редактор отклонил вставку".into());
            }
            Ok(changed)
        })?;
        if changed {
            self.preview_draft(&editor, cx);
            self.checkpoint(cx);
            self.status = crate::hotkeys::display_chord(
                self.appearance
                    .language
                    .text("Вставлено · Ctrl+Z для отмены", "Inserted · Ctrl+Z to undo"),
            );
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
            return Err("Заметка изменилась или недоступна для вставки".into());
        }
        let edit = vault::paste_lines(&state.value(), &state.selections(), text)?;
        self.apply_note_paste(tab.e.clone(), edit, w, cx)
    }

    pub(super) fn paste_note_fragments(
        &mut self,
        id: EntityId,
        fragments: &[&str],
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
            return Err("Заметка изменилась или недоступна для вставки".into());
        }
        let src = state.value();
        let ranges = state.selections();
        let edit = if self.note_live(tab)
            && let Some(edit) =
                vault::paste_live_cells(&src, &ranges, vault::CellPaste::Fragments(fragments))?
        {
            edit
        } else {
            vault::paste_fragments(&src, &ranges, fragments)?
        };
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
        let src = state.value();
        let ranges = state.selections();
        let edit = if self.note_live(tab)
            && !as_link
            && let Some(edit) =
                vault::paste_live_cells(&src, &ranges, vault::CellPaste::Plain(text))?
        {
            edit
        } else {
            vault::paste_note_text(&src, &ranges, text, as_link)?
        };
        self.apply_note_paste(tab.e.clone(), edit, w, cx)
    }

    pub(super) fn format_note(
        &mut self,
        id: EntityId,
        command: &Cmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if let Some(module) = command.disabled_module(&self.workspace) {
            let lang = self.appearance.language;
            return Err(format!(
                "{} · {}",
                lang.text("Модуль выключен", "Module disabled"),
                module.title(lang)
            ));
        }
        if matches!(command, Cmd::RenameHeadingAcrossNotes) {
            let tab = self
                .tabs
                .iter()
                .find(|t| t.e.entity_id() == id)
                .ok_or("Заметка закрыта")?;
            let field = tab.e.read(cx);
            if !self.workspace.composer
                || self.picker.is_some()
                || self.mcp_dialog_open()
                || self.jump_busy(cx)
                || cx.has_active_drag()
                || tab.opening
                || tab.conflict.is_some()
                || tab.picture_paste.pending()
                || tab.html_paste.pending()
                || !field.is_editable()
                || field.is_composing()
                || self.v.changed(&tab.n.path, &tab.n.rev)
                || tab.popout.is_some_and(|handle| handle != w.window_handle())
            {
                return Err(self
                    .appearance
                    .language
                    .text(
                        "Переименование заголовка сейчас недоступно",
                        "Heading rename is unavailable right now",
                    )
                    .into());
            }
            let (row, title) =
                vault::Vault::heading_rename_target(&field.value(), &field.selections())?;
            return self.compose_outline(id, tab.popout, title, Some(row), w, cx);
        }
        if matches!(command, Cmd::Cells(live_table::Cells::ChooseSize)) {
            return self.choose_table_size(id, w, cx);
        }
        if matches!(command, Cmd::PasteClipboard) {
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
                || tab.html_paste.pending()
                || !state.is_editable()
                || state.is_composing()
                || cx.has_active_drag()
                || self.v.changed(&tab.n.path, &tab.n.rev)
            {
                return Err("Заметка изменилась или недоступна для вставки".into());
            }
            let item = live_table::clipboard(cx);
            if self.try_html_only(id, item.as_ref(), w, cx)? {
                return Ok(());
            }
            let item = item.ok_or("Буфер обмена пуст")?;
            if self.route_clipboard(id, item.clone(), true, w, cx)? {
                return Ok(());
            }
            let text = item
                .text()
                .ok_or("В буфере обмена нет поддерживаемого текста")?;
            let state = editor.read(cx);
            let edit = vault::paste_clipboard_text(&state.value(), &state.selections(), &text)?;
            return self.apply_note_paste(editor, edit, w, cx);
        }
        if matches!(command, Cmd::AttachFile) {
            return self.start_attachment(id, paste_picture::Source::Picker, None, w, cx);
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
            return self.paste_html(id, None, true, w, cx);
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
        if let Cmd::Cells(
            mode @ (live_table::Cells::PasteBlock
            | live_table::Cells::RepeatBlock
            | live_table::Cells::PasteTransposed),
        ) = command
        {
            let item = live_table::clipboard(cx);
            let text = item.as_ref().and_then(|i| i.text());
            if self.workspace.convert_html()
                && paste_html::rich_table(item.as_ref(), text.as_deref())
            {
                return self.paste_html_mode(id, item, true, paste_html::Mode::Table(*mode), w, cx);
            }
            let text = text.ok_or("В буфере нет текста таблицы")?;
            if matches!(mode, live_table::Cells::PasteTransposed) {
                return self.paste_transposed_cells(id, &text, w, cx);
            }
            if matches!(mode, live_table::Cells::PasteBlock) {
                return self.paste_html_cells(id, &text, w, cx);
            }
            return self.repeat_table_cells(id, &text, w, cx);
        }
        self.edit_markdown(id, MarkdownEdit::Command(command), w, cx)
    }
    pub(super) fn paste_transposed_cells(
        &mut self,
        id: EntityId,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.edit_markdown(id, MarkdownEdit::Transposed(text), w, cx)
    }

    pub(super) fn toggle_live(
        &mut self,
        id: EntityId,
        mark: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.live_for(id) {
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

    pub(crate) fn rename_outline_heading(
        &mut self,
        id: EntityId,
        row: usize,
        name: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.edit_markdown_at(
            id,
            MarkdownEdit::Command(&Cmd::RenameHeading(name)),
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
        self.edit_markdown_at(
            id,
            MarkdownEdit::Command(&Cmd::Section(action)),
            Some(row),
            w,
            cx,
        )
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
        if let MarkdownEdit::Command(Cmd::InlineJump(action)) = command {
            if tab.opening
                || cx.has_active_drag()
                || tab.picture_paste.pending()
                || state.context_menu_capabilities().is_masked()
            {
                return Err("Дождитесь завершения операции в редакторе".into());
            }
            let target = tab.live.inline_destination(state, state, *action)?;
            if state.selected_range() != target.range {
                self.remember_heading_jump(id, target.range.start, w, cx);
            }
            self.status = editor_menu::show_inline_target(
                &editor,
                *action,
                target,
                true,
                self.appearance.language,
                w,
                cx,
            );
            cx.notify();
            return Ok(());
        }
        if let MarkdownEdit::Command(
            cmd @ (Cmd::CopyCodeBlock
            | Cmd::SelectCodeBlock
            | Cmd::CopySection
            | Cmd::CopySectionBody
            | Cmd::SelectLink
            | Cmd::Occurrence(_)
            | Cmd::CursorVertical(_)
            | Cmd::SelectionHistory(_)
            | Cmd::CycleCursor(_)
            | Cmd::FindSelection
            | Cmd::FindBody),
        ) = command
        {
            if tab.opening
                || cx.has_active_drag()
                || tab.picture_paste.pending()
                || state.context_menu_capabilities().is_masked()
            {
                return Err("Дождитесь завершения операции в редакторе".into());
            }
            self.status =
                editor_menu::readonly_action(&editor, cmd, self.appearance.language, w, cx)?;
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
                | MarkdownEdit::Repeat(_)
                | MarkdownEdit::Transposed(_)
        );
        if table && (tab.opening || !state.is_editable()) {
            return Err("Таблица недоступна для редактирования".into());
        }
        let src = state.value();
        let ranges = state.selections();
        let corner = match command {
            MarkdownEdit::Grip(span, reversed, Cmd::Table(action)) => {
                live_table::Corner::for_span(state, &tab.live.1, span, reversed).after(*action)
            }
            MarkdownEdit::Command(Cmd::Table(action)) => {
                live_table::Corner::capture(state, &tab.live.1).after(*action)
            }
            MarkdownEdit::Grip(span, reversed, Cmd::Cells(_)) => Some(
                live_table::Corner::for_span(state, &tab.live.1, span, reversed),
            ),
            MarkdownEdit::Paste(_)
            | MarkdownEdit::Repeat(_)
            | MarkdownEdit::Transposed(_)
            | MarkdownEdit::Command(Cmd::Cells(_)) => {
                Some(live_table::Corner::capture(state, &tab.live.1))
            }
            _ => None,
        };
        let mut pending_link = None;
        let mut footnote_origin = None;
        let mut section_moves = None;
        let mut cut_lines = None;
        let mut cut_item = None;
        let mut cut_cells = None;
        let edit = match command {
            MarkdownEdit::Command(
                cmd @ (Cmd::EditLink
                | Cmd::InsertToken(_)
                | Cmd::RemoveLink
                | Cmd::ToggleEmbed
                | Cmd::EditCaption
                | Cmd::RemoveAlias
                | Cmd::ResizeImage(_)),
            ) => {
                if !state.is_editable() || tab.opening {
                    return Err("Заметка недоступна для редактирования".into());
                }
                let action = match cmd {
                    Cmd::EditLink => vault::LinkEdit::Edit,
                    Cmd::InsertToken(kind) => vault::LinkEdit::Insert(*kind),
                    Cmd::EditCaption => vault::LinkEdit::Caption,
                    Cmd::RemoveAlias => vault::LinkEdit::RemoveAlias,
                    Cmd::ToggleEmbed => vault::LinkEdit::ToggleEmbed,
                    Cmd::ResizeImage(size) => vault::LinkEdit::ImageSize(*size),
                    _ => vault::LinkEdit::Remove,
                };
                vault::edit_link(&src, &ranges, action)?
            }
            MarkdownEdit::Command(Cmd::CopyFragmentUri(target)) => {
                let block = matches!(target, FragmentUri::LocalBlock | FragmentUri::ObsidianBlock);
                let obsidian = matches!(
                    target,
                    FragmentUri::ObsidianSection | FragmentUri::ObsidianBlock
                );
                let [(range, _)] = ranges.as_slice() else {
                    return Err("Оставьте один курсор или одно выделение".into());
                };
                if tab.opening
                    || cx.has_active_drag()
                    || state.context_menu_capabilities().is_masked()
                {
                    return Err("Дождитесь завершения операции в редакторе".into());
                }
                let end = if range.is_empty() {
                    range.start
                } else {
                    src.floor_char_boundary(range.end - 1)
                };
                let first = state
                    .text()
                    .byte_to_line_idx(range.start, ropey::LineType::LF);
                let last = state.text().byte_to_line_idx(end, ropey::LineType::LF);
                let mark = vault::Bookmark::covering_rows(&tab.n.path, &src, first, last, block)?;
                let uri = self.v.saved_fragment_uri_for(&mark, &src, obsidian)?;
                cx.write_to_clipboard(ClipboardItem::new_string(uri));
                editor.update(cx, |e, cx| e.focus(w, cx));
                self.status = self
                    .appearance
                    .language
                    .text("URI фрагмента скопирован", "Fragment URI copied")
                    .into();
                cx.notify();
                return Ok(());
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
            | MarkdownEdit::Repeat(_)
            | MarkdownEdit::Transposed(_)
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
                    MarkdownEdit::Transposed(text) => {
                        vault::paste_transposed(&src, sel, text, false)?
                    }
                    MarkdownEdit::Repeat(text) => {
                        let mut edit = vault::repeat_cells(&src, sel, text)?;
                        edit.selections[0].1 = ranges[0].1;
                        edit
                    }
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
                    MarkdownEdit::Command(Cmd::Cells(
                        action @ (ClearContents | CutRange | ReplaceCellText | PrependCellText
                        | AppendCellText),
                    )) => {
                        let (edit, copy) = action.clipboard_edit(&src, sel, cx)?;
                        cut_cells = copy;
                        edit
                    }
                    MarkdownEdit::Command(Cmd::Cells(scope))
                    | MarkdownEdit::Grip(_, _, Cmd::Cells(scope)) => {
                        if let Some(part) = scope.html_scope() {
                            live_table::write_html_cells(
                                vault::copy_table_html(&src, sel, part)?,
                                cx,
                            )?;
                            self.status = self
                                .appearance
                                .language
                                .text("Таблица скопирована", "Table copied")
                                .into();
                            editor.update(cx, |state, cx| state.focus(w, cx));
                            cx.notify();
                            return Ok(());
                        }
                        let selecting = matches!(scope, SelectRow | SelectColumn | SelectTable);
                        let plain = matches!(
                            scope,
                            CopyText | CopyRowText | CopyColumnText | CopyTableText
                        );
                        let scope = match scope {
                            CopyText | CopyRange => vault::TableCopy::Range,
                            CopyRowText | CopyRow | SelectRow => vault::TableCopy::Row,
                            CopyColumnText | CopyColumn | SelectColumn => vault::TableCopy::Column,
                            CopyTableText | CopyTable | SelectTable => vault::TableCopy::Table,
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
                        let copy = if plain {
                            vault::copy_table_text
                        } else {
                            vault::copy_table_part
                        };
                        let text = copy(&src, sel, scope)?;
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
                live_table::Corner::for_span(state, &tab.live.1, span, false).edit(
                    &src,
                    span.clone(),
                    *action,
                )?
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
            MarkdownEdit::Command(Cmd::SelectionClipboard(cut)) => {
                if tab.opening || tab.picture_paste.pending() || (*cut && !state.is_editable()) {
                    return Err("Выделение сейчас недоступно".into());
                }
                let item = selected_clipboard(state, self.note_live(tab), cx)?;
                if !*cut {
                    live_table::write_clipboard(item, cx);
                    self.status = self
                        .appearance
                        .language
                        .text("Выделение скопировано", "Selection copied")
                        .into();
                    cx.notify();
                    return Ok(());
                }
                cut_item = Some(item);
                if self.note_live(tab) && whole_rectangle(state) {
                    vault::replace_cells(&src, state.selected_range(), None)?
                } else {
                    vault::cut_selections(&src, &ranges)?
                }
            }
            MarkdownEdit::Command(Cmd::LineClipboard(cut)) => {
                if tab.opening
                    || state.context_menu_capabilities().is_masked()
                    || cx.has_active_drag()
                {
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
            MarkdownEdit::Command(Cmd::Tasks(action)) => {
                if tab.opening
                    || tab.picture_paste.pending()
                    || tab.html_paste.pending()
                    || (action.changes_text() && !state.is_editable())
                    || state.context_menu_capabilities().is_masked()
                    || cx.has_active_drag()
                {
                    return Err(self
                        .appearance
                        .language
                        .text("Задачи сейчас недоступны", "Tasks unavailable right now")
                        .into());
                }
                vault::edit_tasks(&src, &ranges, *action)?
            }
            MarkdownEdit::Command(Cmd::IndentLines(action)) => {
                if tab.opening
                    || tab.picture_paste.pending()
                    || tab.html_paste.pending()
                    || !state.is_editable()
                    || state.context_menu_capabilities().is_masked()
                    || cx.has_active_drag()
                {
                    return Err(self
                        .appearance
                        .language
                        .text(
                            "Изменение отступов сейчас недоступно",
                            "Cannot change indentation right now",
                        )
                        .into());
                }
                vault::indent_lines(
                    &src,
                    &ranges,
                    *action,
                    self.workspace.indent as usize,
                    self.workspace.hard_tabs,
                )?
            }
            MarkdownEdit::Command(Cmd::ChangeCase(action)) => {
                if tab.opening
                    || tab.picture_paste.pending()
                    || tab.html_paste.pending()
                    || !state.is_editable()
                    || state.context_menu_capabilities().is_masked()
                    || cx.has_active_drag()
                {
                    return Err(self
                        .appearance
                        .language
                        .text(
                            "Изменение регистра сейчас недоступно",
                            "Cannot change case right now",
                        )
                        .into());
                }
                vault::change_case(&src, &ranges, *action)?
            }
            MarkdownEdit::Command(Cmd::ReorderLines(action)) => {
                if tab.opening {
                    return Err("Дождитесь открытия заметки".into());
                }
                if *action != vault::LineAction::SelectLines {
                    if !state.is_editable() {
                        return Err("Заметка доступна только для чтения".into());
                    }
                    if tab.picture_paste.pending()
                        || tab.html_paste.pending()
                        || cx.has_active_drag()
                    {
                        return Err(self
                            .appearance
                            .language
                            .text(
                                "Дождитесь завершения вставки или перетаскивания",
                                "Finish pasting or dragging first",
                            )
                            .into());
                    }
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
                if tab.picture_paste.pending() || tab.html_paste.pending() || cx.has_active_drag() {
                    return Err(self
                        .appearance
                        .language
                        .text(
                            "Дождитесь завершения вставки или перетаскивания",
                            "Finish pasting or dragging first",
                        )
                        .into());
                }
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
            MarkdownEdit::Command(Cmd::RenameHeading(value)) => {
                if tab.opening
                    || !state.is_editable()
                    || cx.has_active_drag()
                    || tab.picture_paste.pending()
                    || tab.html_paste.pending()
                    || whole_rectangle(state)
                {
                    return Err("Редактор недоступен для этой команды".into());
                }
                let caret =
                    heading.map(|row| state.text().line_to_byte_idx(row, ropey::LineType::LF));
                let name = value
                    .clone()
                    .or_else(|| live_table::clipboard(cx).and_then(|item| item.text()))
                    .ok_or("Скопируйте новое название заголовка")?;
                if let Some(at) = caret {
                    self.v
                        .rename_local_heading(&tab.n.path, &src, &[(at..at, false)], &name)?
                } else {
                    self.v
                        .rename_local_heading(&tab.n.path, &src, &ranges, &name)?
                }
            }
            MarkdownEdit::Command(Cmd::InsertToc) => {
                if tab.opening
                    || !state.is_editable()
                    || cx.has_active_drag()
                    || tab.picture_paste.pending()
                    || tab.html_paste.pending()
                    || whole_rectangle(state)
                {
                    return Err("Редактор недоступен для этой команды".into());
                }
                self.v
                    .edit_toc(&src, &ranges, self.workspace.links.markdown)?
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
            MarkdownEdit::Command(Cmd::DefineFootnote) => {
                if tab.opening
                    || !state.is_editable()
                    || cx.has_active_drag()
                    || tab.picture_paste.pending()
                    || tab.html_paste.pending()
                {
                    return Err("Редактор недоступен для этой команды".into());
                }
                let (edit, origin) = vault::define_footnote(&src, &ranges)?;
                footnote_origin = Some(origin);
                edit
            }
            MarkdownEdit::Command(cmd @ (Cmd::FootnoteLabels | Cmd::RenameFootnote(_))) => {
                if tab.opening
                    || !state.is_editable()
                    || cx.has_active_drag()
                    || tab.picture_paste.pending()
                    || tab.html_paste.pending()
                {
                    return Err("Редактор недоступен для этой команды".into());
                }
                let label = match cmd {
                    Cmd::RenameFootnote(Some(value)) => Some(value.clone()),
                    Cmd::RenameFootnote(None) => Some(
                        live_table::clipboard(cx)
                            .and_then(|item| item.text())
                            .ok_or("Скопируйте новую метку сноски")?,
                    ),
                    _ => None,
                };
                vault::footnote_labels(&src, &ranges, label.as_deref())?
            }
            MarkdownEdit::Command(Cmd::ConvertFootnote(to_inline)) => {
                if tab.opening || !state.is_editable() {
                    return Err("Редактор недоступен для этой команды".into());
                }
                vault::convert_footnote(&src, &ranges, *to_inline)?
            }
            MarkdownEdit::Command(Cmd::InsertFootnote(inline)) => {
                if tab.opening
                    || !state.is_editable()
                    || state.is_composing()
                    || cx.has_active_drag()
                    || tab.picture_paste.pending()
                    || tab.html_paste.pending()
                {
                    return Err(self
                        .appearance
                        .language
                        .text(
                            "Завершите ввод перед вставкой сноски",
                            "Finish editing before inserting a footnote",
                        )
                        .into());
                }
                vault::insert_footnote(&src, &ranges, *inline)?
            }
            MarkdownEdit::Command(Cmd::Format(style)) => {
                vault::toggle_format(&src, &ranges, *style)?
            }
            MarkdownEdit::Command(Cmd::Table(action)) => vault::edit_table_at_corner(
                &src,
                &ranges,
                *action,
                Some(tab.live.1.table_anchor.right(state)),
            )?,
            MarkdownEdit::Command(Cmd::Lines(style)) => {
                if tab.opening || !state.is_editable() {
                    return Err(self
                        .appearance
                        .language
                        .text(
                            "Редактор недоступен для этой команды",
                            "The editor is unavailable for this command",
                        )
                        .into());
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
            cmd @ (Cmd::InsertToc
            | Cmd::InsertFootnote(_)
            | Cmd::InsertMath(_)
            | Cmd::InsertMermaid
            | Cmd::InsertToken(_)
            | Cmd::ReorderLines(_)
            | Cmd::ConvertFootnote(_)
            | Cmd::RenameHeading(_)
            | Cmd::DefineFootnote
            | Cmd::FootnoteLabels
            | Cmd::RenameFootnote(_)
            | Cmd::ChangeCase(_)
            | Cmd::IndentLines(_)
            | Cmd::Tasks(_)
            | Cmd::ListEdit(_)
            | Cmd::Lines(_)
            | Cmd::SelectionClipboard(_)
            | Cmd::LineClipboard(_)
            | Cmd::Section(_)
            | Cmd::EditCaption
            | Cmd::RemoveAlias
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
            if (matches!(cmd, Cmd::Section(_))
                || matches!(cmd, Cmd::Tasks(action) if action.is_jump()))
                && !changed
                && edit.selections[0].0.is_empty()
            {
                self.remember_heading_jump(id, edit.selections[0].0.start, w, cx);
            }
            editor.update(cx, |field, cx| -> vault::Result<()> {
                if field.is_composing() || field.value().as_ref() != src.as_ref() {
                    return Err("Содержимое редактора изменилось".into());
                }
                field.focus(w, cx);
                if matches!(
                    cmd,
                    Cmd::InsertToc
                        | Cmd::InsertFootnote(_)
                        | Cmd::InsertMath(_)
                        | Cmd::InsertMermaid
                        | Cmd::InsertToken(_)
                        | Cmd::RenameHeading(_)
                        | Cmd::DefineFootnote
                        | Cmd::FootnoteLabels
                        | Cmd::RenameFootnote(_)
                        | Cmd::ConvertFootnote(_)
                        | Cmd::Section(_)
                        | Cmd::SelectionClipboard(_)
                        | Cmd::LineClipboard(_)
                        | Cmd::ReorderLines(_)
                        | Cmd::ChangeCase(_)
                        | Cmd::IndentLines(_)
                        | Cmd::Tasks(_)
                        | Cmd::ListEdit(_)
                        | Cmd::Lines(_)
                ) {
                    if field.selections() != ranges {
                        return Err("Выделение изменилось".into());
                    }
                    if changed {
                        if !field.replace_exact_selection_edit(
                            edit.range,
                            edit.text,
                            edit.selections,
                            w,
                            cx,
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
            if let Some(item) = cut_item {
                live_table::write_clipboard(item, cx);
            }
            if changed && let Some(text) = cut_lines {
                write_lines(text, cx);
            }
            let message = if changed {
                if let Some(origin) = footnote_origin {
                    self.remember_marker(id, origin);
                }
                if let Some(moves) = section_moves {
                    let change = outline::Transition::new(&src, &editor.read(cx).value(), moves);
                    self.record_section_change(id, change, w.window_handle());
                }
                self.preview_draft(&editor, cx);
                self.checkpoint(cx);
                match cmd {
                    Cmd::RenameHeading(_) => self.appearance.language.text(
                        "Заголовок и ссылки в этой заметке обновлены. Проверьте ссылки из других заметок.",
                        "Heading and links in this note updated. Check links from other notes.",
                    ),
                    Cmd::InsertToc => self.appearance.language.text("Оглавление обновлено · Ctrl+Z для отмены", "Table of contents updated · Ctrl+Z to undo"),
                    Cmd::InsertFootnote(_) if ranges.len() > 1 => self.appearance.language.text("Сноски вставлены · Ctrl+Z для отмены", "Footnotes inserted · Ctrl+Z to undo"),
                    Cmd::InsertFootnote(_) | Cmd::DefineFootnote => self.appearance.language.text("Введите текст сноски", "Enter footnote text"),
                    Cmd::InsertMath(_) => self.appearance.language.text("Введите формулу", "Enter a formula"),
                    Cmd::InsertMermaid => self.appearance.language.text("Редактируйте диаграмму Mermaid", "Edit the Mermaid diagram"),
                    Cmd::RenameFootnote(_) => self.appearance.language.text("Метка сноски изменена во всех ссылках", "Footnote label renamed across all references"),
                    Cmd::ConvertFootnote(_) => self.appearance.language.text("Сноска преобразована", "Footnote converted"),
                    Cmd::ResizeImage(vault::ImageSize::Select) => {
                        "Введите ширину или размер, например 480x320"
                    }
                    Cmd::ResizeImage(vault::ImageSize::Reset) => {
                        self.appearance.language.text("Размер изображения сброшен · Ctrl+Z для отмены", "Image size reset · Ctrl+Z to undo")
                    }
                    Cmd::ResizeImage(_) => self.appearance.language.text("Размер изображения изменён · Ctrl+Z для отмены", "Image resized · Ctrl+Z to undo"),
                    Cmd::RemoveAlias => self.appearance.language.text("Псевдоним убран · Ctrl+Z для отмены", "Alias removed · Ctrl+Z to undo"),
                    Cmd::EditCaption => self.appearance.language.text("Введите подпись · Ctrl+Z для отмены", "Enter a caption · Ctrl+Z to undo"),
                    Cmd::InsertToken(vault::InlineToken::Wiki) => self.appearance.language.text("Вики-ссылка вставлена", "Wiki link inserted"),
                    Cmd::InsertToken(vault::InlineToken::Embed) => self.appearance.language.text("Ссылка для встраивания добавлена", "Embed inserted"),
                    Cmd::InsertToken(vault::InlineToken::Tag) => self.appearance.language.text("Тег добавлен", "Tag inserted"),
                    Cmd::ToggleEmbed => self.appearance.language.text("Отображение ссылки изменено · Ctrl+Z для отмены", "Link display changed · Ctrl+Z to undo"),
                    Cmd::Section(vault::SectionAction::MoveUp | vault::SectionAction::MoveDown) => {
                        self.appearance.language.text("Порядок разделов изменён · Ctrl+Z для отмены", "Sections reordered · Ctrl+Z to undo")
                    }
                    Cmd::Section(_) => self.appearance.language.text("Уровни заголовков изменены · Ctrl+Z для отмены", "Heading levels changed · Ctrl+Z to undo"),
                    Cmd::Tasks(_) => self.appearance.language.text("Отметки задач изменены · Ctrl+Z для отмены", "Task checkboxes changed · Ctrl+Z to undo"),
                    Cmd::IndentLines(_) => self.appearance.language.text("Отступы изменены · Ctrl+Z для отмены", "Indentation changed · Ctrl+Z to undo"),
                    Cmd::ListEdit(_) => self.appearance.language.text("Список или цитата изменены · Ctrl+Z для отмены", "List or quote changed · Ctrl+Z to undo"),
                    Cmd::ChangeCase(_) => self.appearance.language.text("Регистр изменён · Ctrl+Z для отмены", "Text case changed · Ctrl+Z to undo"),
                    Cmd::ReorderLines(vault::LineAction::InsertRule) => self.appearance.language.text("Горизонтальная черта вставлена", "Horizontal rule inserted"),
                    Cmd::Lines(vault::LineStyle::ClearHeading) => self.appearance.language.text("Оформление заголовков снято", "Heading formatting removed"),
                    Cmd::SelectionClipboard(true) => self.appearance.language.text("Выделение вырезано · Ctrl+Z для отмены", "Selection cut · Ctrl+Z to undo"),
                    Cmd::LineClipboard(true) => self.appearance.language.text("Строки вырезаны · Ctrl+Z для отмены", "Lines cut · Ctrl+Z to undo"),
                    _ => self.appearance.language.text("Строки изменены · Ctrl+Z для отмены", "Lines changed · Ctrl+Z to undo"),
                }
            } else if matches!(cmd, Cmd::RenameHeading(_)) {
                self.appearance
                    .language
                    .text("Название не изменилось", "Heading unchanged")
            } else if matches!(cmd, Cmd::InsertToc) {
                self.appearance.language.text(
                    "Оглавление уже актуально",
                    "Table of contents is up to date",
                )
            } else if matches!(cmd, Cmd::SelectionClipboard(true)) {
                self.appearance
                    .language
                    .text("Пустые ячейки скопированы", "Empty cells copied")
            } else if matches!(cmd, Cmd::Section(vault::SectionAction::SelectBody)) {
                self.appearance
                    .language
                    .text("Содержимое раздела выделено", "Section contents selected")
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
            } else if matches!(cmd, Cmd::FootnoteLabels) {
                self.appearance.language.text(
                    "Метки выделены. Введите новое имя",
                    "Labels selected. Type a new name",
                )
            } else if matches!(cmd, Cmd::EditCaption) {
                "Введите подпись ссылки или вложения"
            } else if let Cmd::Tasks(action) = cmd {
                match action {
                    vault::TaskAction::NextOpen | vault::TaskAction::PreviousOpen => {
                        self.appearance.language.text(
                            "Переход к незавершённой задаче",
                            "Jumped to unfinished task",
                        )
                    }
                    vault::TaskAction::NextDone | vault::TaskAction::PreviousDone => self
                        .appearance
                        .language
                        .text("Переход к выполненной задаче", "Jumped to completed task"),
                    vault::TaskAction::NextCustom | vault::TaskAction::PreviousCustom => {
                        self.appearance.language.text(
                            "Переход к задаче с особым статусом",
                            "Jumped to task with custom status",
                        )
                    }
                    vault::TaskAction::SelectCustom => self.appearance.language.text(
                        "Выделены флажки с особым статусом",
                        "Custom task markers selected",
                    ),
                    vault::TaskAction::SelectStatuses => self.appearance.language.text(
                        "Выделены символы статуса задач",
                        "Task status characters selected",
                    ),
                    vault::TaskAction::SelectDone => self
                        .appearance
                        .language
                        .text("Выделены выполненные задачи", "Checked boxes selected"),
                    vault::TaskAction::SelectOpen => self
                        .appearance
                        .language
                        .text("Выделены незавершённые задачи", "Unchecked boxes selected"),
                    _ => self
                        .appearance
                        .language
                        .text("Отметки задач не изменились", "Task checkboxes unchanged"),
                }
            } else if matches!(cmd, Cmd::IndentLines(_)) {
                self.appearance
                    .language
                    .text("Отступы не изменились", "Indentation unchanged")
            } else if matches!(cmd, Cmd::ListEdit(vault::ListKey::Renumber)) {
                self.appearance.language.text(
                    "Нумерация уже последовательная",
                    "List numbering is already sequential",
                )
            } else if matches!(cmd, Cmd::ChangeCase(_)) {
                self.appearance
                    .language
                    .text("Регистр не изменился", "Text case unchanged")
            } else if select {
                "Строки выделены"
            } else {
                self.appearance
                    .language
                    .text("Строки не изменились", "Lines unchanged")
            };
            self.status = hotkeys::display_chord(message);
            cx.notify();
            return Ok(());
        }
        if table {
            let navigation = matches!(
                command,
                MarkdownEdit::Command(Cmd::Table(vault::TableAction::NextCellDown))
            );
            if live_table::apply_directed(&editor, &src, edit, Some(&tab.live.1), corner, w, cx)? {
                self.preview_draft(&editor, cx);
                self.checkpoint(cx);
                self.status = "Таблица изменена".into();
            } else if !navigation {
                self.status = "Таблица не изменилась".into();
            }
            if let Some(text) = cut_cells {
                live_table::write_cells(text, cx);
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
                state.replace_command_range(start..end, &edit.text, w, cx);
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
        let message = if let Some((link, at)) = pending_link {
            let value = editor.read(cx).value();
            if value.len() != src.len() + edit.text.len()
                || value.get(at..at + edit.text.len()) != Some(edit.text.as_str())
                || !value.starts_with(&src[..at])
                || !value.ends_with(&src[at..])
            {
                return Err("Не удалось подтвердить вставку ID. Ссылка не скопирована".into());
            }
            cx.write_to_clipboard(ClipboardItem::new_string(link));
            self.appearance.language.text(
                "Ссылка скопирована · Ctrl+Z отменит добавление ID",
                "Link copied · Ctrl+Z undoes adding the ID",
            )
        } else if matches!(command, MarkdownEdit::Toggle(_)) {
            self.appearance.language.text(
                "Задача изменена · Ctrl+Z для отмены",
                "Task changed · Ctrl+Z to undo",
            )
        } else {
            self.appearance.language.text(
                "Форматирование · Ctrl+Z для отмены",
                "Formatting applied · Ctrl+Z to undo",
            )
        };
        self.status = hotkeys::display_chord(message);
        self.checkpoint(cx);
        cx.notify();
        Ok(())
    }
}
