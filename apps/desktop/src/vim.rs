//! Modal note commands. All positions are UTF-8 byte offsets into the editor rope.
use super::*;
use gpui_component::input::Rope;
use ropey::{LineType::LF, extra::esoterica::ropes_are_instances};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

mod mcp;
mod objects;

#[derive(Clone, Default)]
pub(super) struct State {
    insert: bool,
    visual: Option<(usize, usize, bool)>,
    pending: String,
    snapshot: Option<(Rope, Range<usize>, bool, usize)>,
    register: Option<(Arc<str>, bool)>,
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
    fn vertical(&self, at: usize, row: usize) -> usize {
        let col = self
            .rope()
            .slice(self.start(self.row(at))..at)
            .to_string()
            .graphemes(true)
            .count();
        let start = self.start(row);
        let text = self.rope().slice(start..self.end(row)).to_string();
        text.grapheme_indices(true)
            .nth(col)
            .map_or_else(|| self.line_end(row), |(i, _)| start + i)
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
                return Some(self.vertical(
                    at,
                    if key == 'j' {
                        (row + n).min(self.row(self.last()))
                    } else {
                        row.saturating_sub(n).max(self.row(self.first()))
                    },
                ));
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
    Replace(Range<usize>, String, usize),
    History(bool),
}
fn cursor(at: usize) -> Action {
    Action::Select(at..at, false)
}

impl State {
    pub(super) fn label(&self) -> String {
        let mode = if self.insert {
            "INSERT"
        } else if let Some((_, _, lines)) = self.visual {
            if lines { "V-LINE" } else { "VISUAL" }
        } else {
            "NORMAL"
        };
        if self.pending.is_empty() {
            mode.into()
        } else {
            format!("{mode} · {}", self.pending)
        }
    }
    // A window can lose activation while its editor retains GPUI keyboard focus.
    // Cancel partial operators, preserving the insertion mode and the local register.
    fn interrupt(&mut self) -> bool {
        if self.pending.is_empty() {
            return false;
        }
        self.pending.clear();
        if self.visual.is_none() {
            self.snapshot = None;
        }
        true
    }

    pub(super) fn observe(editor: &Entity<EditorState>, cx: &mut Context<Desk>) {
        use gpui_component::input::InputEvent;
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
        self.insert = false;
        self.visual = None;
        self.pending.clear();
        self.snapshot = None;
    }
    fn select(&mut self, s: &Source, anchor: usize, head: usize, lines: bool) -> Action {
        self.visual = Some((anchor, head, lines));
        let range = if lines {
            s.lines(anchor, head)
        } else {
            anchor.min(head)..s.step(anchor.max(head), true)
        };
        Action::Select(range, head < anchor)
    }
    fn operate(&mut self, s: &Source, op: char, mut range: Range<usize>, lines: bool) -> Action {
        self.visual = None;
        if range.start < s.first() || range.end > s.last() {
            return Action::None;
        }
        if matches!(op, '<' | '>') {
            return s.rows_edit(op, range);
        }
        self.insert = op == 'c';
        if range.is_empty() {
            if lines && range.start == s.last() && range.start > s.first() && op == 'd' {
                self.register = Some(("".into(), true));
                return Action::Replace(range.start - 1..range.end, String::new(), range.start - 1);
            }
            return cursor(range.start);
        }
        let mut saved = s.rope().slice(range.clone()).to_string();
        if lines && saved.ends_with('\n') {
            saved.pop();
        }
        self.register = Some((saved.into(), lines));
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
        let at = s.0.cursor().max(s.first());
        let row = s.row(at);
        let selection = s.0.selected_range();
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
            self.reset();
            return cursor(at);
        }
        let prefix = std::mem::take(&mut self.pending);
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
        let suffix = before.trim_start_matches(|c: char| c.is_ascii_digit());
        let op = suffix.chars().next();
        let count = before[..before.len() - suffix.len()]
            .parse::<usize>()
            .unwrap_or(0);
        let right = suffix
            .get(1..)
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1);
        let n = (count.max(1) * right).min(9999);
        if prefix.ends_with(['i', 'a']) {
            let head = self.visual.map_or(at, |(_, h, _)| h);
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
        if prefix.ends_with('g') && key != 'g' {
            return Action::None;
        }
        if key == 'g' && !prefix.ends_with('g') {
            self.pending = format!("{prefix}g");
            return Action::None;
        }
        if let Some(op) = op {
            if key == op {
                return self.operate(s, op, s.lines(at, s.start(row + n - 1)), true);
            }
            let explicit = count != 0 || suffix.len() > 1;
            if let Some(to) = s.movement(at, key, if explicit { n } else { 0 }, true) {
                let lines = matches!(key, 'j' | 'k' | 'G' | 'g')
                    || matches!(op, '<' | '>')
                    || (key == '%' && explicit);
                let mut range = if lines {
                    s.lines(at, to)
                } else {
                    at.min(to)..at.max(to)
                };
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
        if let Some(to) = s.movement(head, key, count.min(9999), false) {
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
            'p' | 'P' => {
                let Some((text, lines)) = &self.register else {
                    return Action::None;
                };
                if *lines {
                    let (at, text, offset) = if key == 'p' {
                        (s.end(row), format!("\n{text}"), 1)
                    } else {
                        (s.start(row), format!("{text}\n"), 0)
                    };
                    Action::Replace(at..at, text, at + offset)
                } else {
                    let pos = if key == 'p' {
                        s.step(at, true).min(s.end(row))
                    } else {
                        at
                    };
                    let last = text
                        .grapheme_indices(true)
                        .next_back()
                        .map_or(0, |(i, _)| i);
                    Action::Replace(pos..pos, text.to_string(), pos + last)
                }
            }
            'u' | '\x12' => Action::History(key == 'u'),
            _ => Action::None,
        }
    }

    fn remember(&mut self, e: &EditorState) {
        self.snapshot = (!self.pending.is_empty() || self.visual.is_some()).then(|| {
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
        return (!m.shift && matches!(k.key.as_str(), "r" | "к")).then_some('\x12');
    }
    match k.key.as_str() {
        "escape" => Some('\x1b'),
        "left" | "backspace" => Some('h'),
        "right" | "space" => Some('l'),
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
                    '4' => '$',
                    '5' => '%',
                    '9' => '(',
                    '0' => ')',
                    '[' | 'х' | 'Х' => '{',
                    ']' | 'ъ' | 'Ъ' => '}',
                    '\'' | 'э' | 'Э' => '"',
                    '6' => '^',
                    _ => c.to_ascii_uppercase(),
                }
            } else {
                match c {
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

    pub(super) fn vim_key(
        &mut self,
        detached: bool,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.workspace.vim_mode || cx.has_active_drag() {
            return false;
        }
        let Some(key) = binding(&e.keystroke) else {
            return false;
        };
        let tab = if detached {
            self.window_tab(w.window_handle())
        } else {
            if self.preview() || self.selected_link(false).is_some() {
                return false;
            }
            self.visible_note().filter(|t| t.popout.is_none())
        };
        let Some(tab) = tab else { return false };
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
        let paired = matches!(key, 'u' | '\x12') && self.paired_step(tab, key == 'u', cx).is_some();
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
            && (!tab.vim.pending.is_empty()
                || matches!(key, 'd' | 'c' | 'y' | 'g' | 'v' | 'V' | '<' | '>'))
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
        if key == '/' && tab.vim.pending.is_empty() {
            tab.vim.reset();
            if !e.is_held {
                tab.find_in_editor(false, w, cx);
            }
            cx.notify();
            return true;
        }
        let action = tab
            .vim
            .command(&Source(field, &self.workspace, &tab.live), key);
        match action {
            Action::None => (),
            Action::Select(range, backward) => editor.update(cx, |field, cx| {
                field.set_selections(vec![(range, backward)], cx)
            }),
            Action::Replace(range, text, at) => {
                if !editor.update(cx, |field, cx| {
                    field.replace_exact_selection_edit(range, text, vec![(at..at, false)], w, cx)
                }) {
                    tab.vim.reset();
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
