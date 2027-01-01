//! Modal note commands. All positions are UTF-8 byte offsets into the editor rope.
use super::*;
use gpui_component::input::Rope;
use ropey::{LineType::LF, extra::esoterica::ropes_are_instances};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

mod changes;
mod columns;
use columns::Column;
mod ex;
mod find;
mod folds;
mod macros;
mod marks;
mod mcp;
mod numbers;
mod objects;
mod registers;
mod repeat;
mod search;
mod viewport;
use changes::parse_prefix;

#[derive(Clone, Default)]
pub(super) struct State {
    insert: bool,
    visual: Option<(usize, usize, bool)>,
    pending: String,
    ex: Option<ex::Line>,
    history: Arc<Vec<String>>,
    last_find: Option<(char, String)>,
    word_search: Option<search::Word>,
    column: Option<Column>,
    half_page: Option<usize>,
    last_edit: Option<repeat::Change>,
    recording: Option<repeat::Recording>,
    snapshot: Option<(Rope, Range<usize>, bool, usize)>,
    registers: registers::Registers,
    marks: marks::Marks,
    macros: macros::Macros,
}

struct Source<'a>(&'a EditorState, &'a vault::Workspace, &'a live::Index);
impl Source<'_> {
    fn rope(&self) -> &Rope {
        self.0.text()
    }
    fn first(&self) -> usize {
        self.0.visible_start()
    }
    fn last(&self) -> usize {
        self.rope().len()
    }
    fn row(&self, at: usize) -> usize {
        self.rope().byte_to_line_idx(at, LF)
    }
    fn start(&self, row: usize) -> usize {
        self.rope()
            .line_to_byte_idx(row.clamp(self.row(self.first()), self.row(self.last())), LF)
            .max(self.first())
    }
    fn end(&self, row: usize) -> usize {
        if row >= self.row(self.last()) {
            self.last()
        } else {
            self.start(row + 1).saturating_sub(1).max(self.first())
        }
    }
    fn step(&self, at: usize, forward: bool) -> usize {
        self.0.source_grapheme_step(at, forward).max(self.first())
    }
    fn line_end(&self, row: usize) -> usize {
        let end = self.end(row);
        if end > self.start(row) {
            self.step(end, false)
        } else {
            end
        }
    }
    fn indent(&self, row: usize) -> usize {
        let start = self.start(row);
        start
            + self
                .rope()
                .slice(start..self.end(row))
                .chars()
                .take_while(|c| matches!(c, ' ' | '\t'))
                .count()
    }
    fn class(&self, at: usize) -> u8 {
        match self.rope().slice(at..).chars().next() {
            None => 0,
            Some(c) if c.is_whitespace() => 0,
            Some(c) if c.is_alphanumeric() || c == '_' => 1,
            _ => 2,
        }
    }
    fn word_class(&self, at: usize, big: bool) -> u8 {
        let kind = self.class(at);
        if big { kind.min(1) } else { kind }
    }

    fn word(&self, mut at: usize, key: char) -> usize {
        let class = |pos| self.word_class(pos, key.is_ascii_uppercase());
        let key = key.to_ascii_lowercase();
        if key == 'b' {
            while at > self.first() && class(self.step(at, false)) == 0 {
                at = self.step(at, false);
            }
            if at == self.first() {
                return at;
            }
            at = self.step(at, false);
            let kind = class(at);
            while at > self.first() && class(self.step(at, false)) == kind {
                at = self.step(at, false);
            }
        } else {
            if key == 'e' {
                at = self.step(at, true);
            } else {
                let kind = class(at);
                while at < self.last() && class(at) == kind {
                    at = self.step(at, true);
                }
            }
            while at < self.last() && class(at) == 0 {
                at = self.step(at, true);
            }
            if key == 'e' && at < self.last() {
                let kind = class(at);
                while self.step(at, true) < self.last() && class(self.step(at, true)) == kind {
                    at = self.step(at, true);
                }
            }
        }
        at
    }
    fn lines(&self, a: usize, b: usize) -> Range<usize> {
        let end = self.end(self.row(a.max(b)));
        self.start(self.row(a.min(b)))..(end + 1).min(self.last())
    }
    fn word_object(&self, at: usize, around: bool, n: usize, big: bool) -> Option<Range<usize>> {
        let start = self.start(self.row(at));
        let end = self.end(self.row(at));
        if at >= end {
            return None;
        }
        let (mut a, mut b) = (at, at);
        let kind = |offset| self.word_class(offset, big);
        let class = kind(at);
        while a > start && kind(self.step(a, false)) == class {
            a = self.step(a, false);
        }
        for i in 0..n {
            if i > 0 {
                while b < end && kind(b) == 0 {
                    b = self.step(b, true);
                }
            }
            if b == end {
                break;
            }
            let current = kind(b);
            while b < end && kind(b) == current {
                b = self.step(b, true);
            }
        }
        if around {
            let tail = b;
            while b < end && kind(b) == 0 {
                b = self.step(b, true);
            }
            if b == tail && class != 0 {
                while a > start && kind(self.step(a, false)) == 0 {
                    a = self.step(a, false);
                }
            } else if class == 0 && b < end {
                let current = kind(b);
                while b < end && kind(b) == current {
                    b = self.step(b, true);
                }
            }
        }
        Some(a..b)
    }

    fn rows_edit(&self, command: char, range: Range<usize>) -> Action {
        let start = self.start(self.row(range.start));
        let src = self.0.value();
        let selection = [(range, false)];
        let result = if command == 'J' {
            vault::reorder_lines(&src, &selection, vault::LineAction::JoinLines)
        } else {
            let action = if command == '>' {
                vault::IndentAction::Increase
            } else {
                vault::IndentAction::Decrease
            };
            vault::indent_lines(
                &src,
                &selection,
                action,
                self.1.indent as usize,
                self.1.hard_tabs,
            )
        };
        let Ok(edit) = result else {
            return Action::None;
        };
        if edit.range.start < self.first()
            || !edit.body_only(&src)
            || src.get(edit.range.clone()) == Some(edit.text.as_str())
        {
            return Action::None;
        }
        let caret = if command == 'J' {
            src[start..self.end(self.row(start))]
                .trim_end_matches([' ', '\t'])
                .len()
                + start
        } else {
            // The replacement can end inside the first row's indentation.
            let prefix = &src[start..edit.range.start];
            let suffix = &src[edit.range.end..];
            start
                + prefix
                    .bytes()
                    .chain(edit.text.bytes())
                    .chain(suffix.bytes())
                    .take_while(|c| matches!(c, b' ' | b'\t'))
                    .count()
        };
        Action::Replace(edit.range, edit.text, caret)
    }

    fn movement(&self, mut at: usize, key: char, count: usize, operator: bool) -> Option<usize> {
        let row = self.row(at);
        let n = count.max(1);
        match key {
            'j' | 'k' => {
                let target = self.adjacent_lines(row, key == 'j', n);
                return Some(self.start(target));
            }
            'g' | 'G' => {
                return Some(self.indent(if key == 'G' && count == 0 {
                    self.row(self.last())
                } else {
                    (self.row(self.first()) + n - 1).min(self.row(self.last()))
                }));
            }
            '%' if count == 0 => return self.partner(at),
            '%' if count <= 100 => {
                let first = self.row(self.first());
                let lines = self.row(self.last()) + 1 - first;
                let target = lines.checked_mul(count)?.div_ceil(100);
                return Some(self.indent(first + target - 1));
            }
            '{' | '}' => {
                let target = self.paragraph(at, key == '}', n);
                return Some(if !operator && target == self.last() {
                    self.line_end(self.row(target))
                } else {
                    target
                });
            }
            '+' => return Some(self.indent((row + n).min(self.row(self.last())))),
            '-' => return Some(self.indent(row.saturating_sub(n).max(self.row(self.first())))),
            '_' => return Some(self.indent((row + n - 1).min(self.row(self.last())))),
            '|' => return Some(self.cell_target(self.start(row)..self.end(row), n - 1)),
            '0' => return Some(self.start(row)),
            '^' => return Some(self.indent(row)),
            '$' => {
                return Some(if operator {
                    self.end(row + n - 1)
                } else {
                    self.line_end(row + n - 1)
                });
            }
            _ => {}
        }
        for _ in 0..n {
            let next = match key {
                'h' => self.step(at, false).max(self.start(row)),
                'l' => self.step(at, true).min(if operator {
                    self.end(row)
                } else {
                    self.line_end(row)
                }),
                'w' | 'e' | 'b' | 'W' | 'E' | 'B' => self.word(at, key),
                _ => return None,
            };
            if next == at {
                break;
            }
            at = next;
        }
        if operator && matches!(key, 'e' | 'E') {
            at = self.step(at, true);
        }
        if !operator && at == self.last() && matches!(key, 'w' | 'e' | 'W' | 'E') {
            at = self.line_end(self.row(at));
        }
        Some(at)
    }
}

enum Action {
    None,
    Select(Range<usize>, bool),
    Viewport(Range<usize>, bool, f64),
    Fold(folds::Request),
    Replace(Range<usize>, String, usize),
    History(bool),
    Macro(char, usize),
}
fn cursor(at: usize) -> Action {
    Action::Select(at..at, false)
}

impl State {
    pub(super) fn label(&self) -> String {
        if self.ex.is_some() {
            return "COMMAND".into();
        }
        let mode = if self.insert {
            "INSERT"
        } else if let Some((_, _, lines)) = self.visual {
            if lines { "V-LINE" } else { "VISUAL" }
        } else {
            "NORMAL"
        };
        let mode = if let Some(name) = self.macros.recording() {
            format!("{mode} · REC @{name}")
        } else {
            mode.to_owned()
        };
        if !self.waiting() {
            mode
        } else {
            format!("{mode} · {}", self.pending_label())
        }
    }
    // A window can lose activation while its editor retains GPUI keyboard focus.
    // Cancel partial operators, preserving the insertion mode and local registers.
    fn interrupt(&mut self) -> bool {
        let cancelled = self.macros.cancel()
            | self.recording.take().is_some()
            | self.column.take().is_some()
            | self.ex.take().is_some();
        if !self.waiting() {
            return cancelled;
        }
        self.pending.clear();
        self.registers.clear_choice();
        if self.visual.is_none() {
            self.snapshot = None;
        }
        true
    }

    pub(super) fn observe(editor: &Entity<EditorState>, cx: &mut Context<Desk>) {
        use gpui_component::input::InputEvent;
        marks::Marks::observe(editor, cx);
        cx.subscribe(editor, |desk, editor, event: &InputEvent, cx| {
            if !desk.workspace.vim_mode || !matches!(event, InputEvent::Blur | InputEvent::Change) {
                return;
            }
            let Some(tab) = desk.tabs.iter_mut().find(|t| t.e == editor) else {
                return;
            };
            if tab.vim.stale(editor.read(cx)) {
                tab.vim.reset();
                cx.notify();
            } else if matches!(event, InputEvent::Blur) && tab.vim.interrupt() {
                cx.notify();
            }
        })
        .detach();
    }

    fn reset(&mut self) {
        self.macros.cancel();
        self.reset_mode();
    }
    fn reset_mode(&mut self) {
        self.ex = None;
        self.column = None;
        self.recording = None;
        self.insert = false;
        self.visual = None;
        self.pending.clear();
        self.registers.clear_choice();
        self.snapshot = None;
    }
    fn command_range(&self, s: &Source) -> Range<usize> {
        match self.visual {
            Some((a, b, true)) => s.lines(a, b),
            Some((a, b, false)) => a.min(b)..s.step(a.max(b), true),
            None => s.0.selected_range(),
        }
    }

    fn select(&mut self, s: &Source, anchor: usize, head: usize, lines: bool) -> Action {
        self.visual = Some((anchor, head, lines));
        Action::Select(self.command_range(s), head < anchor)
    }
    fn operate(&mut self, s: &Source, op: char, mut range: Range<usize>, lines: bool) -> Action {
        self.visual = None;
        if range.start < s.first() || range.end > s.last() {
            return Action::None;
        }
        if matches!(op, 'u' | 'U' | '~') {
            return s.change_case(op, range, false);
        }
        if matches!(op, '<' | '>') {
            return s.rows_edit(op, range);
        }
        self.insert = op == 'c';
        if range.is_empty() {
            if lines
                && (op == 'y' || range.start > s.first())
                && !self.registers.save(op, String::new(), true)
            {
                self.insert = false;
                return Action::None;
            }
            if lines && range.start == s.last() && range.start > s.first() && op == 'd' {
                return Action::Replace(range.start - 1..range.end, String::new(), range.start - 1);
            }
            return cursor(range.start);
        }
        let mut saved = s.rope().slice(range.clone()).to_string();
        if lines && saved.ends_with('\n') {
            saved.pop();
        }
        if !self.registers.save(op, saved, lines) {
            self.insert = false;
            return Action::None;
        }
        if op == 'y' {
            return cursor(range.start);
        }
        if lines {
            if op == 'c' && s.rope().slice(range.clone()).chars().last() == Some('\n') {
                range.end -= 1;
            }
            if op == 'd'
                && range.end == s.last()
                && range.start > s.first()
                && s.rope().slice(range.clone()).chars().last() != Some('\n')
            {
                range.start -= 1;
            }
        }
        let at = range.start;
        Action::Replace(range, String::new(), at)
    }

    fn command(&mut self, s: &Source, key: char) -> Action {
        let pending = self
            .pending
            .trim_start_matches(|c: char| c.is_ascii_digit());
        let mark_motion = pending.ends_with(['\'', '`']);
        let jump = self.visual.is_none()
            && ((pending.is_empty()
                && matches!(
                    key,
                    'H' | 'M' | 'L' | 'G' | '%' | '{' | '}' | '*' | '#' | 'n' | 'N'
                ))
                || (pending == "g" && key == 'g'));
        self.registers.numbered_motion =
            mark_motion || matches!(key, '%' | '(' | ')' | 'n' | 'N' | '{' | '}');
        let result = self.run_command(s, key);
        if jump
            && let Action::Select(range, _) = &result
            && range.is_empty()
            && range.start != s.0.cursor()
        {
            self.marks.set(s.0, '\'', s.0.cursor().max(s.first()));
        }
        self.registers.numbered_motion = false;
        result
    }

    fn run_command(&mut self, s: &Source, key: char) -> Action {
        let at = s.0.cursor().max(s.first());
        let row = s.row(at);
        let selection = self.command_range(s);
        if key == '\x1b' {
            let at = self.visual.map_or_else(
                || {
                    if self.insert && at > s.start(row) {
                        s.step(at, false)
                    } else {
                        at
                    }
                },
                |(_, h, _)| h,
            );
            self.reset_mode();
            return cursor(at);
        }
        let prefix = std::mem::take(&mut self.pending);
        if prefix.ends_with(['m', '\'', '`']) {
            return self.mark_command(s, &prefix, key);
        }
        if let Some(digits) = prefix.strip_suffix('z') {
            let count = digits.parse::<usize>().unwrap_or(0).min(9999);
            return match key {
                'a' | 'A' | 'c' | 'C' | 'o' | 'O' | 'v' | 'M' | 'R' | 'm' | 'r' => {
                    Action::Fold(folds::Request::Cursor(key, count.max(1)))
                }
                'j' | 'k' => self.fold_jump(s, key == 'j', count.max(1)),
                _ => self.align_view(s, key, count).unwrap_or(Action::None),
            };
        }
        if prefix.bytes().all(|c| c.is_ascii_digit()) {
            if key == 'z' {
                self.pending = format!("{prefix}z");
                return Action::None;
            }
            if matches!(key, '\x04' | '\x15' | '\x06' | '\x02') {
                let count = prefix.parse::<usize>().unwrap_or(0).min(9999);
                return self.page_move(s, key, count).unwrap_or(Action::None);
            }
        }
        if key.is_ascii_digit()
            && (key != '0' || prefix.ends_with(|c: char| c.is_ascii_digit()))
            && !prefix.ends_with(['g', 'i', 'a'])
        {
            if prefix.len() < 8 {
                self.pending = format!("{prefix}{key}");
            }
            return Action::None;
        }
        let before = prefix.trim_end_matches(['g', 'i', 'a']);
        let (op, count, explicit, n) = parse_prefix(before);
        if matches!(key, '\x01' | '\x18') {
            let sequential = prefix.ends_with('g');
            if !before.bytes().all(|b| b.is_ascii_digit())
                || prefix.ends_with(['i', 'a'])
                || sequential && self.visual.is_none()
            {
                return Action::None;
            }
            return self.change_numbers(
                s,
                if key == '\x01' { n as i64 } else { -(n as i64) },
                sequential,
            );
        }
        if prefix.ends_with(['i', 'a']) {
            let head = self.visual.map_or(at, |(_, h, _)| h);
            if key == 'p' {
                let (begin, end) = s.paragraph_object(head, prefix.ends_with('a'), n);
                return if let Some(op) = op {
                    self.operate(s, op, s.lines(begin, end), true)
                } else {
                    self.select(s, begin, end, true)
                };
            }
            let Some(r) = s.object(head, key, prefix.ends_with('a'), n) else {
                return Action::None;
            };
            if r.is_empty() && op != Some('c') {
                return Action::None;
            }
            if let Some(op) = op {
                return self.operate(s, op, r, false);
            }
            return self.select(s, r.start, s.step(r.end, false), false);
        }
        if matches!(key, 'i' | 'a')
            && !prefix.ends_with('g')
            && (op.is_some() || self.visual.is_some())
        {
            self.pending = format!("{prefix}{key}");
            return Action::None;
        }
        if prefix == "g" && key == 'v' {
            let Some((a, b, lines)) = self.marks.area(s.0) else {
                return Action::None;
            };
            if let Some(active) = self.visual {
                self.marks.save_area(s, active);
            }
            return self.select(s, a, b, lines);
        }
        if prefix.ends_with('g') && key != 'g' {
            if matches!(key, 'j' | 'k' | '0' | '^' | '$') {
                return self.screen_move(s, key, n, op).unwrap_or(Action::None);
            }
            if matches!(key, 'e' | 'E' | '_') {
                let head = self.visual.map_or(at, |(_, h, _)| h);
                let target = if key == '_' {
                    s.last_nonblank((s.row(head) + n - 1).min(s.row(s.last())))
                } else {
                    s.previous_end(head, key == 'E', n)
                };
                if let Some(op) = op {
                    let end = head.max(target);
                    let end = if end < s.end(s.row(end)) {
                        s.step(end, true)
                    } else {
                        end
                    };
                    return self.operate(s, op, head.min(target)..end, false);
                }
                return if let Some((a, _, lines)) = self.visual {
                    self.select(s, a, target, lines)
                } else {
                    cursor(target)
                };
            }
            if key == 'J' && op.is_none() {
                let (first, last) = if let Some((a, b, _)) = self.visual {
                    (s.row(a.min(b)), s.row(a.max(b)))
                } else {
                    (row, (row + n.max(2) - 1).min(s.row(s.last())))
                };
                if first == last {
                    return Action::None;
                }
                let at = s.end(first);
                let range = at..s.start(last);
                let text = s
                    .rope()
                    .slice(range.clone())
                    .chars()
                    .filter(|c| *c != '\n')
                    .collect();
                self.visual = None;
                return Action::Replace(range, text, at);
            }
            if matches!(key, 'u' | 'U' | '~') {
                if op.is_none() {
                    if self.visual.is_some() {
                        return self.operate(s, key, selection, false);
                    }
                    self.pending = format!("{prefix}{key}");
                } else if op == Some(key) {
                    return self.operate(s, key, s.lines(at, s.start(row + n - 1)), true);
                }
            }
            return Action::None;
        }
        if matches!(key, '\'' | '`')
            || (key == 'm' && prefix.is_empty() && self.registers.selected.is_none())
        {
            self.pending = format!("{prefix}{key}");
            return Action::None;
        }
        if key == 'g' && !prefix.ends_with('g') {
            self.pending = format!("{prefix}g");
            return Action::None;
        }
        if matches!(key, 'f' | 'F' | 't' | 'T') || (key == 'r' && op.is_none()) {
            self.pending = format!("{prefix}{key}");
            return Action::None;
        }
        if matches!(key, ';' | ',') {
            let Some((mut movement, text)) = self.last_find.clone() else {
                return Action::None;
            };
            if key == ',' {
                movement = if movement.is_ascii_uppercase() {
                    movement.to_ascii_lowercase()
                } else {
                    movement.to_ascii_uppercase()
                };
            }
            return self.find(s, movement, &text, op, n, true);
        }
        if matches!(key, '*' | '#' | 'n' | 'N') {
            return self.search(s, key, n, op);
        }
        if matches!(key, 'H' | 'M' | 'L') {
            return self.window_motion(s, key, n, op).unwrap_or(Action::None);
        }
        if let Some(op) = op {
            if key == op {
                return self.operate(s, op, s.lines(at, s.start(row + n - 1)), true);
            }
            if let Some(to) = s.movement(at, key, if explicit { n } else { 0 }, true) {
                let lines = matches!(key, 'j' | 'k' | 'G' | 'g' | '+' | '-' | '_')
                    || matches!(op, '<' | '>')
                    || (key == '%' && explicit);
                let mut range = if lines {
                    s.lines(at, to)
                } else {
                    at.min(to)..at.max(to)
                };
                if matches!(key, '{' | '}')
                    && !lines
                    && range.start == s.start(s.row(range.start))
                    && (range.end == s.last() || range.end == s.start(s.row(range.end)))
                {
                    if range.is_empty() {
                        return Action::None;
                    }
                    return self.operate(s, op, range, true);
                }
                if key == '%' && !lines {
                    range.end = s.step(range.end, true);
                }
                if matches!(key, 'w' | 'W')
                    && range.end > s.end(row)
                    && range.end == s.indent(s.row(range.end))
                    && at < s.end(row)
                {
                    range.end = s.end(s.row(range.end) - 1);
                }
                if matches!(key, 'w' | 'W') && op == 'c' && s.class(at) != 0 {
                    while range.end > at && s.class(s.step(range.end, false)) == 0 {
                        range.end = s.step(range.end, false);
                    }
                }
                return self.operate(s, op, range, lines);
            }
            return Action::None;
        }
        let head = self.visual.map_or(at, |(_, h, _)| h);
        if let Some(mut to) = s.movement(head, key, count.min(9999), false) {
            to = self.logical_target(s, head, key, count.min(9999), to);
            return if let Some((a, _, lines)) = self.visual {
                self.select(s, a, to, lines)
            } else {
                cursor(to)
            };
        }
        if matches!(key, 'v' | 'V') {
            if let Some((a, h, lines)) = self.visual {
                if lines != (key == 'V') {
                    return self.select(s, a, h, !lines);
                }
                self.visual = None;
                return cursor(h);
            }
            return self.select(s, at, at, key == 'V');
        }
        if let Some((a, h, lines)) = self.visual {
            match key {
                'o' | 'O' => return self.select(s, h, a, lines),
                'u' | 'U' | '~' => return self.operate(s, key, selection, lines),
                'p' | 'P' => return self.put(s, key, n),
                's' => return self.operate(s, 'c', selection, lines),
                'S' | 'Y' | 'D' | 'C' => {
                    let op = match key {
                        'Y' => 'y',
                        'D' => 'd',
                        _ => 'c',
                    };
                    return self.operate(s, op, s.lines(a, h), true);
                }
                _ => {}
            }
        }
        if key == 'J' {
            let range = if selection.is_empty() {
                s.lines(at, s.start(row + n.max(2) - 1))
            } else {
                selection
            };
            let action = s.rows_edit(key, range);
            if matches!(action, Action::Replace(..)) {
                self.visual = None;
            }
            return action;
        }
        if matches!(key, 'd' | 'y' | 'c' | 'x' | '<' | '>') && !selection.is_empty() {
            return self.operate(
                s,
                if key == 'x' { 'd' } else { key },
                selection,
                self.visual.is_some_and(|(_, _, l)| l),
            );
        }
        if self.visual.is_some() {
            return Action::None;
        }
        match key {
            'i' | 'a' | 'I' | 'A' => {
                self.insert = true;
                cursor(match key {
                    'I' => s.indent(row),
                    'A' => s.end(row),
                    'a' => s.step(at, true).min(s.end(row)),
                    _ => at,
                })
            }
            'o' | 'O' => {
                let indent = s.rope().slice(s.start(row)..s.indent(row)).to_string();
                let (pos, text, offset) = if key == 'o' {
                    (s.end(row), format!("\n{indent}"), indent.len() + 1)
                } else {
                    (s.start(row), format!("{indent}\n"), indent.len())
                };
                self.insert = true;
                Action::Replace(pos..pos, text, pos + offset)
            }
            'd' | 'y' | 'c' | '<' | '>' => {
                self.pending = format!("{prefix}{key}");
                Action::None
            }
            'x' | 'D' | 'C' => {
                let end = if key == 'x' {
                    s.movement(at, 'l', n, true).unwrap_or(at)
                } else {
                    s.end(row + n - 1)
                };
                self.operate(s, if key == 'C' { 'c' } else { 'd' }, at..end, false)
            }
            'p' | 'P' => self.put(s, key, n),
            'X' => {
                let start = s.movement(at, 'h', n, true).unwrap_or(at);
                self.operate(s, 'd', start..at, false)
            }
            's' => {
                let end = s.movement(at, 'l', n, true).unwrap_or(at);
                self.operate(s, 'c', at..end, false)
            }
            'S' | 'Y' => self.operate(
                s,
                if key == 'Y' { 'y' } else { 'c' },
                s.lines(at, s.start(row + n - 1)),
                true,
            ),
            '~' => {
                let end = s.movement(at, 'l', n, true).unwrap_or(at);
                s.change_case('~', at..end, true)
            }
            'u' | '\x12' => Action::History(key == 'u'),
            _ => Action::None,
        }
    }

    fn remember(&mut self, e: &EditorState) {
        if let Some(record) = &mut self.recording {
            record.begin(e);
        }
        self.snapshot = (self.ex.is_some() || self.waiting() || self.visual.is_some()).then(|| {
            (
                e.text().clone(),
                e.selected_range(),
                e.is_selection_reversed(),
                e.visible_start(),
            )
        });
    }

    fn stale(&self, e: &EditorState) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|(source, r, rev, start)| {
                !ropes_are_instances(source, e.text())
                    || *r != e.selected_range()
                    || *rev != e.is_selection_reversed()
                    || *start != e.visible_start()
            })
    }
}

fn binding(k: &Keystroke) -> Option<char> {
    let m = k.modifiers;
    if m.platform || m.alt {
        return None;
    }
    if m.control {
        return match (m.shift, k.key.as_str()) {
            (false, "a" | "ф") => Some('\x01'),
            (false, "x" | "ч") => Some('\x18'),
            (false, "r" | "к") => Some('\x12'),
            (false, "d" | "в") => Some('\x04'),
            (false, "u" | "г") => Some('\x15'),
            _ => None,
        };
    }
    match k.key.as_str() {
        "escape" => Some('\x1b'),
        "left" | "backspace" => Some('h'),
        "right" | "space" => Some('l'),
        "pageup" if !m.shift => Some('\x02'),
        "pagedown" if !m.shift => Some('\x06'),
        "up" => Some('k'),
        "down" | "enter" => Some('j'),
        "home" => Some('0'),
        "end" => Some('$'),
        "tab" | "delete" => Some('\0'),
        _ => {
            let value = k.key_char.as_deref().unwrap_or(&k.key);
            let mut chars = value.chars();
            let c = chars.next()?;
            let c = hotkeys::russian_letter(c).unwrap_or(c);
            if chars.next().is_some() {
                return None;
            }
            Some(if m.shift {
                match c {
                    ',' | 'б' | 'Б' => '<',
                    '.' | 'ю' | 'Ю' => '>',
                    ';' | 'ж' | 'Ж' => ':',
                    '-' => '_',
                    '\\' => '|',
                    '2' => '@',
                    '"' if k.key == "2" => '@',
                    '3' | '№' => '#',
                    '8' => '*',
                    '4' => '$',
                    '5' => '%',
                    '9' => '(',
                    '0' => ')',
                    '[' | 'х' | 'Х' => '{',
                    ']' | 'ъ' | 'Ъ' => '}',
                    '\'' | 'э' | 'Э' => '"',
                    '6' => '^',
                    '`' | 'Ё' | 'ё' => '~',
                    _ => c.to_ascii_uppercase(),
                }
            } else {
                match c {
                    'ж' => ';',
                    'б' => ',',
                    'ю' => '.',
                    'х' => '[',
                    'ъ' => ']',
                    'э' => '\'',
                    'ё' => '`',
                    _ => c,
                }
            })
        }
    }
}

impl Desk {
    pub(super) fn vim_prompt(&self, tab: Option<&Tab>) -> Option<Div> {
        if !self.workspace.vim_mode {
            return None;
        }
        let line = tab?.vim.ex.as_ref()?;
        Some(
            div()
                .flex_none()
                .px_3()
                .py_1()
                .bg(self.panel())
                .text_color(self.accent())
                .whitespace_nowrap()
                .overflow_hidden()
                .child(line.label()),
        )
    }
    pub(super) fn interrupt_vim(
        &mut self,
        window: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.vim_mode {
            return;
        }
        for tab in &mut self.tabs {
            if tab.popout.map(|h| h.window_id()) == window.map(|h| h.window_id())
                && tab.vim.interrupt()
            {
                cx.notify();
            }
        }
    }

    pub(super) fn paste_ex(&mut self, id: EntityId, cx: &mut Context<Self>) -> bool {
        let Some(t) = self
            .tabs
            .iter_mut()
            .find(|t| t.e.entity_id() == id && t.vim.ex.is_some())
        else {
            return false;
        };
        let field = t.e.read(cx);
        if t.vim.stale(field)
            || field.selection_summary().0 != 1
            || t.opening
            || t.conflict.is_some()
            || field.is_composing()
            || !field.is_editable()
        {
            t.vim.reset();
        } else if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
            && let Some(line) = t.vim.ex.as_mut()
            && line.insert(&text).is_err()
        {
            t.vim.interrupt();
            self.status = self
                .appearance
                .language
                .text(
                    "Ввод Ex отменён. Нужна одна строка до 1024 байт",
                    "Ex cancelled. Expected one line up to 1024 bytes",
                )
                .into();
        }
        cx.notify();
        true
    }

    pub(super) fn vim_key(
        &mut self,
        close_in_window: Option<&mut Option<EntityId>>,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.vim_mode || cx.has_active_drag() {
            return false;
        }
        let tab = if close_in_window.is_some() {
            self.window_tab(w.window_handle())
        } else {
            if self.preview() || self.selected_link(false).is_some() {
                return false;
            }
            self.visible_note().filter(|t| t.popout.is_none())
        };
        let Some(tab) = tab else { return false };
        let literal = tab.vim.awaiting_literal();
        let k = &e.keystroke;
        let entering = tab.vim.ex.is_some();
        if entering
            && (k.modifiers.control || k.modifiers.platform)
            && !k.modifiers.alt
            && matches!(k.key.as_str(), "v" | "м")
            && tab.e.read(cx).focus_handle(cx).is_focused(w)
        {
            let id = tab.e.entity_id();
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                self.paste_ex(id, cx);
            }
            return true;
        }
        if (literal || entering) && (k.modifiers.control || k.modifiers.alt || k.modifiers.platform)
        {
            // A shortcut must never become the replacement character of r.
            if tab.e.read(cx).focus_handle(cx).is_focused(w) {
                let id = tab.e.entity_id();
                if let Some(t) = self.tabs.iter_mut().find(|t| t.e.entity_id() == id) {
                    t.vim.interrupt();
                    cx.notify();
                }
            }
            return false;
        }
        let key = if (literal || entering) && k.key != "escape" {
            '\0'
        } else if k.key == "enter"
            && tab.vim.pending.ends_with('z')
            && !k.modifiers.control
            && !k.modifiers.platform
            && !k.modifiers.alt
        {
            '\r'
        } else if let Some(key) = binding(k) {
            key
        } else {
            return false;
        };
        let editor = tab.e.clone();
        let field = editor.read(cx);
        if !field.focus_handle(cx).is_focused(w)
            || !field.is_editable()
            || field.is_composing()
            || tab.conflict.is_some()
            || tab.opening
            || (tab.vim.insert && key != '\x1b')
        {
            return false;
        }
        let history = if let Some(line) = &tab.vim.ex {
            (k.key == "enter")
                .then(|| line.history_operation())
                .flatten()
        } else {
            matches!(key, 'u' | '\x12').then_some(key == 'u')
        };
        let paired = history.is_some_and(|undo| self.paired_step(tab, undo, cx).is_some());
        let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|t| t.e.entity_id() == editor.entity_id())
        else {
            return false;
        };
        cx.stop_propagation();
        w.prevent_default();
        let field = editor.read(cx);
        // An auto-repeated operator must never complete dd or cc on its own.
        if e.is_held
            && (entering && k.key == "enter"
                || tab.vim.waiting()
                || matches!(
                    key,
                    'q' | '@'
                        | 'm'
                        | '\''
                        | '`'
                        | 'd'
                        | 'c'
                        | 'y'
                        | 'g'
                        | 'z'
                        | 'v'
                        | 'V'
                        | '<'
                        | '>'
                        | 'r'
                        | 'f'
                        | 'F'
                        | 't'
                        | 'T'
                ))
        {
            return true;
        }
        if field.selection_summary().0 > 1 && key != '\x1b' {
            tab.vim.reset();
            if key == 'i' {
                tab.vim.insert = true;
            }
            cx.notify();
            return true;
        }
        if tab.vim.stale(field) {
            tab.vim.reset();
            if key != '\x1b' {
                cx.notify();
                return true;
            }
        }
        if key == ':' && !tab.vim.waiting() && !entering {
            if !e.is_held {
                tab.vim.ex = Some(ex::Line::new(tab.vim.visual.is_some()));
                tab.vim.remember(field);
                cx.notify();
            }
            return true;
        }
        let mut ex_command = None;
        if entering {
            ex_command = match tab.vim.ex_input(k) {
                Ok(command) => command,
                Err(_) => {
                    tab.vim.interrupt();
                    self.status = self
                        .appearance
                        .language
                        .text(
                            "Ввод Ex отменён. Предел 1024 байта",
                            "Ex cancelled. Limit of 1024 bytes",
                        )
                        .into();
                    cx.notify();
                    return true;
                }
            };
            tab.vim.remember(field);
            let Some(command) = ex_command.as_deref() else {
                cx.notify();
                return true;
            };
            if matches!(
                command.trim(),
                "w" | "write" | "q" | "quit" | "wq" | "x" | "exit"
            ) {
                let close = !matches!(command.trim(), "w" | "write");
                let id = editor.entity_id();
                tab.vim.reset();
                cx.notify();
                if !close {
                    self.sync_one_note(id, w, cx);
                } else if let Some(target) = close_in_window {
                    if self.sync_one_note(id, w, cx) {
                        *target = Some(id);
                    }
                } else if self.visible_note().is_some_and(|t| t.e.entity_id() == id) {
                    self.action(Cmd::Close, w, cx);
                }
                return true;
            }
        }
        if key == '/' && !tab.vim.waiting() {
            tab.vim.reset();
            if !e.is_held {
                tab.find_in_editor(false, w, cx);
            }
            cx.notify();
            return true;
        }
        let source = Source(field, &self.workspace, &tab.live);
        let prior = tab.vim.clone();
        let action = if entering && let Some(undo) = history {
            Action::History(undo)
        } else if let Some(command) = ex_command {
            match tab.vim.ex_command(&source, &command) {
                Ok(action) => action,
                Err(error) => {
                    tab.vim = prior;
                    self.status = format!("Vim · {}", ex::message(error, self.appearance.language));
                    cx.notify();
                    return true;
                }
            }
        } else if literal && key != '\x1b' {
            let upper;
            let text = if k.key == "space" {
                " "
            } else if let Some(text) = k.key_char.as_deref() {
                text
            } else if k.modifiers.shift && k.key.chars().count() == 1 {
                upper = k.key.to_uppercase();
                &upper
            } else {
                k.key.as_str()
            };
            tab.vim.apply(&source, key, Some(text))
        } else {
            tab.vim.apply(&source, key, None)
        };
        let action = if let Action::Macro(name, count) = action {
            let result = tab
                .vim
                .play(&editor, &self.workspace, &tab.live, (name, count), w, cx);
            match result {
                Some(action) => action,
                None => {
                    tab.vim = prior;
                    tab.vim.interrupt();
                    self.status = self
                        .appearance
                        .language
                        .text(
                            "Макрос Vim отменён. Изменения не внесены",
                            "Vim macro cancelled. No changes applied",
                        )
                        .into();
                    cx.notify();
                    return true;
                }
            }
        } else {
            action
        };
        let field = editor.read(cx);
        match action {
            Action::Macro(..) => unreachable!(),
            Action::None => (),
            Action::Fold(request) => {
                let applied = self.apply_vim_fold(&editor, request, w, cx);
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.e == editor) {
                    tab.vim.after_fold(editor.read(cx));
                    tab.vim.remember(editor.read(cx));
                }
                if !applied {
                    self.status = self
                        .appearance
                        .language
                        .text(
                            "Нет подходящего блока для сворачивания",
                            "No matching foldable block",
                        )
                        .into();
                }
                cx.notify();
                return true;
            }
            Action::Viewport(range, backward, y) => editor.update(cx, |field, cx| {
                field.set_selections(vec![(range, backward)], cx);
                field.set_scroll_y_f64(y, cx);
            }),
            Action::Select(range, backward) => editor.update(cx, |field, cx| {
                field.set_selections(vec![(range, backward)], cx)
            }),
            Action::Replace(range, text, at) => {
                if !editor.update(cx, |field, cx| {
                    field.replace_exact_selection_edit(range, text, vec![(at..at, false)], w, cx)
                }) {
                    tab.vim = prior;
                    tab.vim.interrupt();
                }
            }
            Action::History(undo) => {
                let revision = field.editor_history().0;
                tab.vim.reset();
                if paired {
                    self.replay_wiki_history(undo, false, w, cx);
                } else {
                    editor.update(cx, |field, cx| {
                        field.replay_editor_step(revision, undo, w, cx)
                    });
                }
                cx.notify();
                return true;
            }
        }
        tab.vim.remember(editor.read(cx));
        cx.notify();
        true
    }
}
