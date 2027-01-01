//! One local Ex command. No external commands, filename expansion or scripts.
use super::*;

mod substitute;

#[derive(Clone, Default)]
pub(super) struct Line {
    text: String,
    caret: usize,
    history: Option<usize>,
    draft: String,
}
impl Line {
    pub(super) fn hash_state(&self, hash: &mut sha2::Sha256) {
        use sha2::Digest;
        hash.update(self.caret.to_le_bytes());
        hash.update(sha2::Sha256::digest(self.text.as_bytes()));
    }
    pub(super) fn new(visual: bool) -> Self {
        let text = if visual {
            "'<,'>".into()
        } else {
            String::new()
        };
        Self {
            caret: text.len(),
            text,
            ..Default::default()
        }
    }
    pub(super) fn history_operation(&self) -> Option<bool> {
        match self.text.trim() {
            "u" | "undo" => Some(true),
            "red" | "redo" => Some(false),
            _ => None,
        }
    }
    pub(super) fn label(&self) -> String {
        let before = &self.text[..self.caret];
        let after = &self.text[self.caret..];
        let start = before
            .grapheme_indices(true)
            .rev()
            .nth(31)
            .map_or(0, |(i, _)| i);
        let end = after
            .grapheme_indices(true)
            .nth(16)
            .map_or(after.len(), |(i, _)| i);
        format!(
            ":{}{}▏{}{}",
            if start > 0 { "…" } else { "" },
            &before[start..],
            &after[..end],
            if end < after.len() { "…" } else { "" }
        )
    }
    fn replace(&mut self, text: String) {
        self.caret = text.len();
        self.text = text;
    }
    pub(super) fn insert(&mut self, text: &str) -> Result<(), Error> {
        if self.text.len() + text.len() > 1024 || text.contains(char::is_control) {
            return Err(LARGE);
        }
        self.text.insert_str(self.caret, text);
        self.caret += text.len();
        Ok(())
    }
    fn input(&mut self, k: &Keystroke, history: &[String]) -> Result<(), Error> {
        let previous = self.text[..self.caret]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = self.caret
            + self.text[self.caret..]
                .graphemes(true)
                .next()
                .map_or(0, str::len);
        match k.key.as_str() {
            "left" => self.caret = previous,
            "right" => self.caret = next,
            "home" => self.caret = 0,
            "end" => self.caret = self.text.len(),
            "backspace" => {
                self.text.drain(previous..self.caret);
                self.caret = previous;
            }
            "delete" => {
                self.text.drain(self.caret..next);
            }
            "up" if !history.is_empty() => {
                if self.history.is_none() {
                    self.draft = self.text.clone();
                }
                let i = self.history.unwrap_or(history.len()).saturating_sub(1);
                self.history = Some(i);
                self.replace(history[i].clone());
            }
            "down" => {
                if let Some(i) = self.history {
                    self.history = (i + 1 < history.len()).then_some(i + 1);
                    self.replace(
                        self.history
                            .map_or_else(|| self.draft.clone(), |j| history[j].clone()),
                    );
                }
            }
            _ => {
                let text = if k.key == "space" {
                    " ".to_owned()
                } else if let Some(value) = &k.key_char {
                    value.to_string()
                } else if k.modifiers.shift {
                    k.key.to_uppercase()
                } else {
                    k.key.to_string()
                };
                if text.graphemes(true).count() == 1 && !text.contains(char::is_control) {
                    self.insert(&text)?;
                }
            }
        }
        Ok(())
    }
}

type Error = &'static str;
const BAD: Error = "Недопустимый диапазон строк";
const LIMIT: usize = 1024 * 1024;
const LARGE: Error = "Слишком большой диапазон Ex";
const EMPTY: Error = "Нет изменений";
const INVALID: Error = "Неизвестная команда Ex";
const YAML: Error = "Команда Ex не может менять YAML";

fn address(
    input: &mut &str,
    here: usize,
    last: usize,
    visual: Option<(usize, usize)>,
    marks: &[(char, usize)],
) -> Result<Option<usize>, Error> {
    let mut row = match input.as_bytes().first() {
        Some(b'.') => {
            *input = &input[1..];
            here
        }
        Some(b'$') => {
            *input = &input[1..];
            last
        }
        Some(b'\'') if input.starts_with("'<") || input.starts_with("'>") => {
            let (a, b) = visual.ok_or(BAD)?;
            let n = if input.starts_with("'<") { a } else { b };
            *input = &input[2..];
            n
        }
        Some(b'\'') => {
            let name = *input.as_bytes().get(1).ok_or(BAD)? as char;
            let row = marks
                .iter()
                .find_map(|&(key, row)| (key == name).then_some(row))
                .ok_or(BAD)?;
            *input = &input[2..];
            row
        }
        Some(b'0'..=b'9') => number(input)?.checked_sub(1).ok_or(BAD)?,
        Some(b'+' | b'-') => here,
        _ => return Ok(None),
    };
    while input.starts_with(['+', '-']) {
        let add = input.starts_with('+');
        *input = &input[1..];
        let n = if input.starts_with(|c: char| c.is_ascii_digit()) {
            number(input)?
        } else {
            1
        };
        row = if add {
            row.checked_add(n)
        } else {
            row.checked_sub(n)
        }
        .ok_or(BAD)?;
    }
    if row > last {
        return Err(BAD);
    }
    Ok(Some(row))
}
fn number(input: &mut &str) -> Result<usize, Error> {
    let n = input.bytes().take_while(u8::is_ascii_digit).count();
    let value = input[..n].parse().map_err(|_| BAD)?;
    *input = &input[n..];
    Ok(value)
}

impl State {
    pub(super) fn ex_input(&mut self, k: &Keystroke) -> Result<Option<String>, Error> {
        let Some(line) = self.ex.as_mut() else {
            return Ok(None);
        };
        match k.key.as_str() {
            "escape" => self.ex = None,
            "backspace" if line.text.is_empty() => self.ex = None,
            "enter" => {
                let text = self.ex.take().ok_or(INVALID)?.text;
                if !text.trim().is_empty() {
                    if self.history.last() != Some(&text) {
                        let history = Arc::make_mut(&mut self.history);
                        if history.len() >= 32 {
                            history.remove(0);
                        }
                        history.push(text.clone());
                    }
                    return Ok(Some(text));
                }
            }
            _ => line.input(k, &self.history)?,
        }
        Ok(None)
    }
    pub(super) fn ex_command(&mut self, s: &Source, text: &str) -> Result<Action, Error> {
        let active = self.visual;
        let action = self.run_ex_command(s, text)?;
        if let Some(area) = active
            && self.visual.is_none()
        {
            self.marks.save_area(s, area);
        }
        Ok(action)
    }

    fn run_ex_command(&mut self, s: &Source, text: &str) -> Result<Action, Error> {
        let mut cmd = text.trim_start();
        let visual = self
            .visual
            .or_else(|| self.marks.area(s.0))
            .map(|(a, b, _)| (s.row(a.min(b)), s.row(a.max(b))));
        let here = self
            .visual
            .map_or_else(|| s.row(s.0.cursor()), |(_, h, _)| s.row(h));
        let last = s.row(s.last());
        let content_last = if s.last() > s.first() && s.start(last) == s.last() {
            last.saturating_sub(1)
        } else {
            last
        };
        let body = vault::note_body_start_chars(s.rope().slice(..).chars())
            .ok_or(YAML)?
            .max(s.first());
        let (first, end, explicit) = if let Some(rest) = cmd.strip_prefix('%') {
            cmd = rest;
            (s.row(body), content_last, true)
        } else {
            let marks = self
                .marks
                .visible(s.0)
                .map(|(name, at)| (name, s.row(at)))
                .collect::<Vec<_>>();
            let start = address(&mut cmd, here, content_last, visual, &marks)?;
            let end = if let Some(rest) = cmd.strip_prefix(',') {
                cmd = rest;
                address(&mut cmd, here, content_last, visual, &marks)?.ok_or(BAD)?
            } else {
                start.unwrap_or(here)
            };
            (start.unwrap_or(here), end, start.is_some())
        };
        let cmd = cmd.trim_start();
        if first > end || first < s.row(s.first()) {
            return Err(BAD);
        }
        if cmd.is_empty() && explicit {
            self.visual = None;
            self.marks.set(s.0, '\'', s.0.cursor().max(s.first()));
            self.macros.record_ex(text);
            return Ok(cursor(s.indent(end).min(s.line_end(end))));
        }
        if let Some(names) = cmd.trim_end().strip_prefix("delmarks") {
            self.macros.cancel();
            if explicit || !(names == "!" || names.starts_with(' ')) || !self.marks.remove(names) {
                return Err(INVALID);
            }
            return Ok(Action::Select(
                s.0.selected_range(),
                s.0.is_selection_reversed(),
            ));
        }
        if let Some(name) = cmd.strip_prefix("mark ").or_else(|| cmd.strip_prefix('k')) {
            self.macros.cancel();
            let name = name.trim();
            if name.len() != 1 || !name.as_bytes()[0].is_ascii_lowercase() {
                return Err(INVALID);
            }
            let at = if explicit {
                s.indent(end).min(s.line_end(end))
            } else {
                s.0.cursor().max(s.first())
            };
            self.marks.set(s.0, name.as_bytes()[0] as char, at);
            return Ok(Action::Select(
                s.0.selected_range(),
                s.0.is_selection_reversed(),
            ));
        }
        let verb = cmd.trim_end();
        let fold = verb.strip_suffix('!').unwrap_or(verb);
        if matches!(fold, "foldopen" | "foldo" | "foldclose" | "foldc") {
            let closed = matches!(fold, "foldclose" | "foldc");
            let nested = verb.ends_with('!');
            self.macros.cancel();
            return Ok(Action::Fold(folds::Request::Lines {
                first,
                last: end,
                closed,
                nested,
            }));
        }
        if first < s.row(body) {
            return Err(YAML);
        }
        let range = s.start(first)..s.end(end);
        if range.len() > LIMIT {
            return Err(LARGE);
        }
        let mut words = cmd.split_ascii_whitespace();
        let verb = words.next().unwrap_or_default();
        let action = match cmd.trim_end() {
            _ if matches!(
                verb,
                "d" | "delete" | "y" | "yank" | "pu" | "pu!" | "put" | "put!"
            ) =>
            {
                let name = match words.next() {
                    Some(value) => {
                        let name = value.chars().next().ok_or(INVALID)?;
                        if value.len() != 1
                            || !registers::Registers::supported(name)
                            || words.next().is_some()
                        {
                            return Err(INVALID);
                        }
                        Some(name)
                    }
                    None => None,
                };
                self.registers.selected = name;
                if verb.starts_with('p') {
                    let saved = self.registers.read().cloned();
                    self.registers.clear_choice();
                    let (text, _) = saved.ok_or(EMPTY)?;
                    if text.len() >= LIMIT {
                        return Err(LARGE);
                    }
                    let (pos, inserted, start) = if verb.ends_with('!') {
                        let pos = s.start(end);
                        (pos, format!("{text}\n"), pos)
                    } else {
                        let pos = s.end(end);
                        (pos, format!("\n{text}"), pos + 1)
                    };
                    let last = text.rsplit('\n').next().unwrap_or_default();
                    let caret = start + text.len() - last.trim_start().len();
                    Action::Replace(pos..pos, inserted, caret)
                } else {
                    let result = self.operate(
                        s,
                        if verb.starts_with('d') { 'd' } else { 'y' },
                        s.lines(s.start(first), s.start(end)),
                        true,
                    );
                    self.registers.clear_choice();
                    result
                }
            }
            "j" | "join" => {
                let end = if !explicit {
                    (end + 1).min(content_last)
                } else {
                    end
                };
                if end <= first {
                    return Err(BAD);
                }
                s.rows_edit('J', s.lines(s.start(first), s.start(end)))
            }
            ">" | "<" => s.rows_edit(
                if cmd.starts_with('>') { '>' } else { '<' },
                s.lines(s.start(first), s.start(end)),
            ),
            _ if cmd.starts_with("sort") => {
                let opts = &cmd[4..];
                if !opts.is_empty() && !opts.starts_with(['!', ' ']) {
                    return Err(INVALID);
                }
                let range = if explicit {
                    range
                } else {
                    body..s.end(content_last)
                };
                if range.start >= range.end {
                    return Err(EMPTY);
                }
                if range.len() > LIMIT {
                    return Err(LARGE);
                }
                let old = s.rope().slice(range.clone()).to_string();
                let result = sort(&old, opts)?;
                if result == old {
                    return Err(EMPTY);
                }
                let pos = range.start;
                Action::Replace(range, result, pos)
            }
            _ if cmd.starts_with('s') => {
                let old = s.rope().slice(range.clone()).to_string();
                let (new, offset) =
                    substitute::apply(&old, cmd.strip_prefix("substitute").unwrap_or(&cmd[1..]))?;
                let pos = range.start + offset;
                Action::Replace(range, new, pos)
            }
            _ => return Err(INVALID),
        };
        if let Action::Replace(range, after, _) = &action {
            let edit = vault::FormatEdit {
                range: range.clone(),
                text: after.clone(),
                selections: vec![],
            };
            if range.start < body || !edit.body_only(&s.0.value()) {
                return Err(YAML);
            }
            self.last_edit = None;
        }
        if matches!(action, Action::None) {
            return Err(EMPTY);
        }
        self.visual = None;
        self.column = None;
        self.macros.record_ex(text);
        Ok(action)
    }
}

pub(super) fn message(error: Error, lang: vault::UiLanguage) -> Error {
    lang.text(
        error,
        match error {
            BAD => "Invalid line range",
            LARGE => "Range too large",
            EMPTY => "No changes",
            YAML => "Cannot edit frontmatter with Ex",
            "Недопустимый шаблон замены" => "Invalid substitution pattern",
            "Совпадений нет" => "Pattern not found",
            _ => "Unsupported Ex command",
        },
    )
}

fn sort(old: &str, options: &str) -> Result<String, Error> {
    let reverse = options.starts_with('!');
    let flags = options.strip_prefix('!').unwrap_or(options).trim();
    if !flags.chars().all(|c| matches!(c, 'u' | 'i' | 'n' | ' ')) {
        return Err(INVALID);
    }
    let mut rows: Vec<_> = old.split('\n').collect();
    if rows.len() > 65536 {
        return Err(LARGE);
    }
    let key = |s: &str| {
        if flags.contains('i') {
            s.to_lowercase()
        } else {
            s.to_owned()
        }
    };
    if flags.contains('n') {
        rows.sort_by_cached_key(|s| {
            s.split_ascii_whitespace()
                .next()
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(i64::MIN)
        });
    } else {
        rows.sort_by_cached_key(|s| key(s));
    }
    if reverse {
        rows.reverse();
    }
    if flags.contains('u') {
        rows.dedup_by(|a, b| key(a) == key(b));
    }
    Ok(rows.join("\n"))
}
