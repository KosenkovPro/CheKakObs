use super::*;
mod blocks;
mod comments;
mod editor_index;
mod headings;
mod picker_page;
pub(crate) use picker_page::JumpPage;

enum JumpIndex {
    Headings(headings::Index),
    Blocks(blocks::Index),
}

impl JumpIndex {
    fn offset(&self) -> usize {
        match self {
            Self::Headings(i) => i.offset(),
            Self::Blocks(i) => i.offset(),
        }
    }
    fn turn(&self, offset: usize) -> bool {
        match self {
            Self::Headings(i) => i.turn(offset),
            Self::Blocks(i) => i.turn(offset),
        }
    }
    fn line(&self, input: &str, selected: usize) -> Option<usize> {
        match self {
            Self::Headings(i) => i.line(input, selected),
            Self::Blocks(i) => i.line(input, selected),
        }
    }
    fn rows(&self, input: &str, lang: vault::UiLanguage) -> Vec<(String, Cmd)> {
        match self {
            Self::Headings(i) => i.rows(input, lang),
            Self::Blocks(i) => i.rows(input, lang),
        }
    }
}

pub(crate) use editor_index::EditorIndexSession;
use gpui_component::input::{Position, Rope};
use ropey::{LineType, extra::esoterica::ropes_are_instances};

// Coordinates use the same one-based UTF-16 columns as the status bar.
// Take a persistent rope snapshot rather than copying the whole note.
pub(crate) struct Target {
    id: EntityId,
    source: Rope,
    row: usize,
    loading: Option<Loading>,
    blocks: bool,
    pub(crate) reading: bool,
}

struct Loading {
    result: std::rc::Rc<std::cell::OnceCell<Option<JumpIndex>>>,
    _task: Task<()>,
}

pub(crate) struct Location {
    pub(crate) line: usize,
    pub(crate) column: usize,
    byte: usize,
    end: usize,
    heading_only: bool,
}

impl Target {
    pub(crate) fn new(editor: &Entity<EditorState>, cx: &App) -> Self {
        let state = editor.read(cx);
        let source = state.text().clone();
        let row = source.byte_to_line_idx(state.cursor(), LineType::LF) + 1;
        Self {
            id: editor.entity_id(),
            source,
            row,
            loading: None,
            blocks: false,
            reading: false,
        }
    }
    pub(crate) fn line_target(
        editor: &Entity<EditorState>,
        reading_offset: Option<usize>,
        cx: &App,
    ) -> Self {
        let mut target = Self::new(editor, cx);
        if let Some(offset) = reading_offset {
            target.reading = true;
            target.row = target.source.byte_to_line_idx(offset, LineType::LF) + 1;
        }
        target
    }
    pub(crate) fn indexed<T: 'static>(
        editor: &Entity<EditorState>,
        reading: bool,
        blocks: bool,
        cx: &mut Context<T>,
        ready: fn(&mut T, &mut Context<T>),
    ) -> Self {
        let mut target = Self::new(editor, cx);
        target.reading = reading;
        target.blocks = blocks;
        let source = target.source.clone();
        let editor = editor.downgrade();
        let result = std::rc::Rc::new(std::cell::OnceCell::new());
        let slot = std::rc::Rc::downgrade(&result);
        let task = cx.spawn(async move |owner, cx| {
            let (source, index) = cx
                .background_executor()
                .spawn(async move {
                    let text = source.to_string();
                    let index = if blocks {
                        JumpIndex::Blocks(blocks::Index::new(&text, reading))
                    } else {
                        JumpIndex::Headings(headings::Index::new(&text))
                    };
                    (source, index)
                })
                .await;
            let _ = owner.update(cx, |owner, cx| {
                let Some(slot) = slot.upgrade() else { return };
                let valid = editor.upgrade().is_some_and(|e| {
                    let state = e.read(cx);
                    !state.is_composing() && ropes_are_instances(&source, state.text())
                });
                let _ = slot.set(valid.then_some(index));
                ready(owner, cx);
            });
        });
        target.loading = Some(Loading {
            result,
            _task: task,
        });
        target
    }
    pub(crate) fn pending(&self) -> bool {
        self.loading
            .as_ref()
            .is_some_and(|h| h.result.get().is_none())
    }
    fn index(&self) -> Option<&JumpIndex> {
        self.loading.as_ref()?.result.get()?.as_ref()
    }
    pub(crate) fn is_indexed(&self) -> bool {
        self.loading.is_some()
    }
    pub(crate) fn placeholder(&self, lang: vault::UiLanguage) -> &'static str {
        if self.blocks && !self.reading {
            lang.text(
                "^id, text:фраза, :строка, %%комментарий, code:rust, is:duplicate или is:orphan",
                "^id, text:phrase, :line, %%comment, code:rust, is:duplicate or is:orphan",
            )
        } else if self.blocks {
            lang.text(
                "^id, text:фраза, :строка, code:rust, is:duplicate или is:orphan",
                "^id, text:phrase, :line, code:rust, is:duplicate or is:orphan",
            )
        } else if self.is_indexed() {
            lang.text(
                "Заголовок, #Раздел#Тема или :номер строки",
                "Heading, #Parent#Topic or :line number",
            )
        } else if self.reading {
            lang.text(
                "Строка исходника · 42, +10, -3",
                "Source line · 42, +10, -3",
            )
        } else {
            lang.text(
                "Строка или строка:столбец · 42, 42:5, +10, -3",
                "Line or line:column · 42, 42:5, +10, -3",
            )
        }
    }
    pub(crate) fn title(&self, lang: vault::UiLanguage) -> &'static str {
        if self.blocks {
            lang.text("ПЕРЕЙТИ К БЛОКУ", "GO TO BLOCK")
        } else if self.is_indexed() {
            lang.text("ПЕРЕЙТИ К ЗАГОЛОВКУ", "GO TO HEADING")
        } else {
            lang.text("ПЕРЕЙТИ К СТРОКЕ", "GO TO LINE")
        }
    }
    pub(crate) fn offset(&self) -> usize {
        self.index().map_or(0, JumpIndex::offset)
    }
    pub(crate) fn turn(&self, offset: usize) -> bool {
        self.index().is_some_and(|index| index.turn(offset))
    }
    pub(crate) fn footer(&self, lang: vault::UiLanguage) -> &'static str {
        if self.is_indexed() {
            lang.text(
                "PgUp/PgDn  Листать    Ctrl+PgUp/PgDn  Страница    Enter  Перейти    Esc  Отмена",
                "PgUp/PgDn  Scroll    Ctrl+PgUp/PgDn  Page    Enter  Go to    Esc  Cancel",
            )
        } else if self.reading {
            lang.text(
                "Enter  Перейти      Esc  Отмена      ± от верха окна",
                "Enter  Go to      Esc  Cancel      ± from viewport top",
            )
        } else {
            lang.text(
                "Enter  Перейти      Esc  Отмена      Столбец в UTF-16",
                "Enter  Go to      Esc  Cancel      UTF-16 column",
            )
        }
    }
    fn lines(&self) -> usize {
        self.source
            .byte_to_line_idx(self.source.len(), LineType::LF)
            + 1
    }
    fn resolve(&self, input: &str, lang: vault::UiLanguage) -> Result<Location, String> {
        let input = input.trim();
        let total = self.lines();
        if input.is_empty() {
            return Err(format!(
                "{} {} / {total} · {}",
                lang.text("Текущая строка", "Current line"),
                self.row,
                lang.text(
                    "Введите номер строки или смещение",
                    "Enter a line number or offset"
                )
            ));
        }
        if self.reading && input.contains(':') {
            return Err(lang
                .text(
                    "В режиме чтения укажите только строку",
                    "Enter only a line number in Reading view",
                )
                .into());
        }
        let (raw, col) = input.split_once(':').unwrap_or((input, "1"));
        let number = |s: &str| {
            s.parse::<usize>()
                .ok()
                .filter(|_| s.bytes().all(|b| b.is_ascii_digit()))
        };
        let line = if let Some(offset) = raw.strip_prefix('+') {
            number(offset).and_then(|n| self.row.checked_add(n))
        } else if let Some(offset) = raw.strip_prefix('-') {
            number(offset).and_then(|n| self.row.checked_sub(n))
        } else {
            number(raw)
        }
        .filter(|i| (1..=total).contains(i))
        .ok_or_else(|| format!("{} 1–{total}", lang.text("Укажите строку", "Choose a line")))?;
        let source = &self.source;
        let start = source.line_to_byte_idx(line - 1, LineType::LF);
        let mut end = if line == total {
            source.len()
        } else {
            source.line_to_byte_idx(line, LineType::LF) - 1
        };
        if end > start && source.try_slice(end - 1..end).is_ok_and(|s| s == "\r") {
            end -= 1;
        }
        let first = source.byte_to_utf16_idx(start);
        let max = source.byte_to_utf16_idx(end) - first + 1;
        let column = number(col)
            .filter(|n| (1..=max).contains(n))
            .ok_or_else(|| {
                format!(
                    "{} {line} · {} 1–{max}",
                    lang.text("Строка", "Line"),
                    lang.text("Укажите столбец", "Choose a column")
                )
            })?;
        let offset = first + column - 1;
        let byte = source.utf16_to_byte_idx(offset);
        if source.byte_to_utf16_idx(byte) != offset {
            return Err(lang
                .text(
                    "Столбец внутри символа UTF-16. Выберите соседний столбец",
                    "This column splits a UTF-16 character. Choose an adjacent column.",
                )
                .into());
        }
        Ok(Location {
            line,
            column,
            byte,
            end,
            // Nested titles render inside ordinary quote or list rows.
            heading_only: self.is_indexed()
                && !self.blocks
                && !matches!(self.index(), Some(JumpIndex::Headings(index)) if index.nested_line(line)),
        })
    }

    pub(crate) fn rows(&self, input: &str, lang: vault::UiLanguage) -> Vec<(String, Cmd)> {
        if self.is_indexed() {
            return self
                .index()
                .map_or_else(Vec::new, |index| index.rows(input, lang));
        }
        let Ok(at) = self.resolve(input, lang) else {
            return vec![];
        };
        let start = self.source.line_to_byte_idx(at.line - 1, LineType::LF);
        let first = self.source.byte_to_char_idx(start);
        let last = self.source.byte_to_char_idx(at.end);
        let cursor = self.source.byte_to_char_idx(at.byte);
        let left = first.max(cursor.saturating_sub(60).min(last.saturating_sub(140)));
        let right = last.min(left + 140);
        let snippet = self
            .source
            .slice(self.source.char_to_byte_idx(left)..self.source.char_to_byte_idx(right));
        let text = if first == last {
            lang.text("Пустая строка", "Empty line").to_string()
        } else {
            format!(
                "{}{}{}",
                if left > first { "…" } else { "" },
                snippet,
                if right < last { "…" } else { "" }
            )
        };
        if self.reading {
            return vec![(
                format!("{} {}   {text}", lang.text("Стр.", "Ln"), at.line),
                Cmd::GoToLine,
            )];
        }
        vec![(
            format!(
                "{} {} · {} {}   {text}",
                lang.text("Стр.", "Ln"),
                at.line,
                lang.text("Стлб.", "Col"),
                at.column
            ),
            Cmd::GoToLine,
        )]
    }
    pub(crate) fn hint(&self, input: &str, lang: vault::UiLanguage) -> String {
        if self.pending() {
            if self.blocks {
                return lang.text("Поиск блоков…", "Finding blocks…").into();
            }
            return lang.text("Поиск заголовков…", "Finding headings…").into();
        }
        if self.is_indexed() {
            return if self.index().is_none() {
                lang.text(
                    "Заметка изменилась. Откройте переход заново",
                    "Note changed. Reopen the picker",
                )
            } else if self.blocks && self.reading && input.trim().starts_with("%%") {
                lang.text(
                    "Для поиска комментариев откройте редактор",
                    "Open the editor to find comments",
                )
            } else if self.blocks {
                lang.text("Нет подходящих блоков", "No matching blocks")
            } else {
                lang.text("Подходящих заголовков нет", "No matching headings")
            }
            .into();
        }
        if self.reading {
            let total = self.lines();
            return if input.trim().is_empty() {
                format!(
                    "{} {} / {total}",
                    lang.text("Строка исходника", "Source line"),
                    self.row
                )
            } else if input.contains(':') {
                lang.text(
                    "В режиме чтения укажите только строку",
                    "Enter only a line number in Reading view",
                )
                .into()
            } else {
                format!("{} 1–{total}", lang.text("Укажите строку", "Choose a line"))
            };
        }
        self.resolve(input, lang).err().unwrap_or_else(|| {
            format!(
                "{} · {}",
                lang.text("Всего строк", "Total lines"),
                self.lines()
            )
        })
    }
    pub(crate) fn prepare(
        &self,
        editor: &Entity<EditorState>,
        input: &str,
        selected: usize,
        lang: vault::UiLanguage,
        cx: &App,
    ) -> Result<Location, String> {
        if !self.matches_editor(editor, cx) {
            return Err(lang
                .text(
                    "Заметка изменилась. Откройте переход заново",
                    "Note changed. Reopen Go to.",
                )
                .into());
        }
        if self.is_indexed() {
            let line = self
                .index()
                .and_then(|index| index.line(input, selected))
                .ok_or(if self.blocks {
                    lang.text("Блок не найден", "Block not found")
                } else {
                    lang.text("Заголовок не найден", "Heading not found")
                })?;
            if let Some(column) = self.comment_column(selected) {
                return self.resolve(&format!("{line}:{column}"), lang);
            }
            return self.resolve(&line.to_string(), lang);
        }
        self.resolve(input, lang)
    }
}

impl Location {
    pub(crate) fn reading_index(&self, rows: &[vault::ReadingLine]) -> Option<usize> {
        let row = u32::try_from(self.line.checked_sub(1)?).ok()?;
        rows.iter().position(|line| {
            line.depth == 0 && (!self.heading_only || line.heading) && line.covers_row(row)
        })
    }
    pub(crate) fn moves(&self, editor: &Entity<EditorState>, cx: &App) -> bool {
        editor.read(cx).selections() != [(self.byte..self.byte, false)]
    }
    pub(crate) fn apply(&self, editor: &Entity<EditorState>, w: &mut Window, cx: &mut App) {
        self.apply_in_view(editor, true, w, cx);
    }

    pub(crate) fn apply_in_view(
        &self,
        editor: &Entity<EditorState>,
        focus: bool,
        w: &mut Window,
        cx: &mut App,
    ) {
        editor.update(cx, |field, cx| {
            field.unfold_at(Position::new((self.line - 1) as u32, 0), cx);
            field.set_selected_range(self.byte..self.byte, cx);
            if focus {
                field.focus(w, cx);
            }
        });
        w.refresh();
    }
}

impl Desk {
    pub(super) fn navigation_editor(&self, cx: &App) -> Option<Entity<EditorState>> {
        if self.graph.is_some() || self.review.is_some() || self.move_progress.is_some() {
            return None;
        }
        if let Some(link) = self.selected_link(false) {
            return self.linked_input(link, cx).ok().map(|(_, editor)| editor);
        }
        let t = self.visible_note()?;
        (!self.preview() && !t.opening && !t.e.read(cx).is_composing()).then(|| t.e.clone())
    }
    pub(super) fn start_line_jump(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let reading = self.selected_link(false).is_none() && self.preview();
        if let Some(editor) = self.jump_source(reading, cx) {
            let offset = reading.then(|| {
                self.tabs[self.active]
                    .reading_scroll
                    .capture(editor.read(cx).text())
                    .map_or(0, |p| p.0)
            });
            self.start_picker(
                picker::Mode::GoTo(Target::line_target(&editor, offset, cx)),
                w,
                cx,
            );
        }
    }
    pub(super) fn start_index_jump(
        &mut self,
        blocks: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reading = self.selected_link(false).is_none() && self.preview();
        if let Some(editor) = self.jump_source(reading, cx) {
            let target = Target::indexed(&editor, reading, blocks, cx, |desk, cx| {
                if let Some(p) = &desk.picker
                    && matches!(&p.mode, picker::Mode::GoTo(t) if t.is_indexed())
                {
                    desk.filter_picker(p.input.read(cx).value().to_string(), 0, cx);
                }
            });
            self.start_picker(picker::Mode::GoTo(target), w, cx);
        }
    }
    pub(super) fn main_fragment_row(
        &mut self,
        editor: EntityId,
        text: &str,
        link: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u32> {
        use crate::navigation::{FragmentJump, fragment_destination};
        let reading = self.selected_link(false).is_none() && self.preview();
        match fragment_destination(text, link, self.appearance.language) {
            Ok(FragmentJump::Line(row)) => return Some(row),
            Ok(FragmentJump::Choose(choice)) => {
                let query = choice.query;
                if self.picker.is_none()
                    && !self.mcp_dialog_open()
                    && self
                        .jump_source(reading, cx)
                        .is_some_and(|e| e.entity_id() == editor)
                {
                    self.start_index_jump(true, w, cx);
                    if let Some(p) = &self.picker
                        && matches!(&p.mode, picker::Mode::GoTo(t) if t.blocks && t.id == editor)
                    {
                        p.input
                            .clone()
                            .update(cx, |input, cx| input.set_value(query.clone(), w, cx));
                        self.filter_picker(query, 0, cx);
                        return None;
                    }
                }
                self.status = choice.message;
            }
            Err(reason) => self.status = reason,
        }
        cx.notify();
        None
    }

    pub(crate) fn jump_source(&self, reading: bool, cx: &App) -> Option<Entity<EditorState>> {
        if !reading {
            return self.navigation_editor(cx);
        }
        let t = self.visible_note()?;
        (self.selected_link(false).is_none()
            && self.enabled(&Cmd::GoToHeading)
            && t.reading
            && t.popout.is_none()
            && !t.e.read(cx).is_composing())
        .then(|| t.e.clone())
    }
    pub(super) fn choose_line_jump(
        &mut self,
        selected: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reading = matches!(self.picker.as_ref().map(|p| &p.mode),
            Some(picker::Mode::GoTo(t)) if t.reading);
        let Some(editor) = self.jump_source(reading, cx) else {
            return;
        };
        let ready = !reading
            || self
                .visible_note()
                .is_some_and(|t| self.embeds.media_ready(t, cx));
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let picker::Mode::GoTo(target) = &p.mode else {
            return;
        };
        match target.prepare(
            &editor,
            &p.input.read(cx).value(),
            selected,
            self.appearance.language,
            cx,
        ) {
            Ok(location) if reading => {
                let Some(index) = location.reading_index(&self.page).filter(|_| ready) else {
                    p.error = self
                        .appearance
                        .language
                        .text(
                            "Строка недоступна в режиме чтения",
                            "Line unavailable in reading view",
                        )
                        .into();
                    cx.notify();
                    return;
                };
                self.dismiss_picker(w, cx);
                let scroll = &self.tabs[self.active].reading_scroll;
                if scroll.at_body_row() != Some(index)
                    && let Some(origin) = self.visit(cx)
                {
                    self.back.push(origin);
                    self.ahead.clear();
                }
                Self::reveal_reading_row(&mut self.page, index);
                self.tabs[self.active]
                    .reading_scroll
                    .remember_folds(&self.page);
                scroll.scroll_to_top_of_item(index);
                self.view_focus.focus(w, cx);
                cx.notify();
            }
            Ok(location) => {
                let remember = location.moves(&editor, cx);
                self.dismiss_picker(w, cx);
                if remember && let Some(origin) = self.visit(cx) {
                    self.back.push(origin);
                    self.ahead.clear();
                }
                location.apply(&editor, w, cx);
            }
            Err(error) => {
                p.error = error;
                cx.notify();
            }
        }
    }
}
