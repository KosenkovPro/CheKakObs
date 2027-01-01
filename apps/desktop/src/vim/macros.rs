//! Per-tab modal recordings. Playback produces one ordinary editor action.
//! No native events, Ex, history, file operations or recursive calls.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const MAX_KEYS: usize = 512;
const MAX_INPUT: usize = 64 * 1024;
const MAX_NOTE: usize = 1024 * 1024;

#[derive(Clone)]
enum Step {
    Input(Input),
    Ex(Arc<str>),
    Call(char, usize),
}

#[derive(Clone)]
struct Input {
    key: char,
    literal: Option<Arc<str>>,
    inserted: Option<Arc<str>>,
}

#[derive(Default, Clone)]
struct Tape {
    bytes: usize,
    steps: Vec<Step>,
}
impl Tape {
    fn push(&mut self, step: Step) -> bool {
        let bytes = self.bytes
            + match &step {
                Step::Input(input) => {
                    input.literal.as_deref().map_or(0, str::len)
                        + input.inserted.as_deref().map_or(0, str::len)
                }
                Step::Ex(text) => text.len(),
                Step::Call(..) => 0,
            };
        if bytes > MAX_INPUT || self.steps.len() >= MAX_KEYS {
            return false;
        }
        self.steps.push(step);
        self.bytes = bytes;
        true
    }
}

#[derive(Clone, Default)]
pub(super) struct Macros {
    saved: BTreeMap<char, Arc<Tape>>,
    draft: Option<(char, Arc<Tape>)>,
    last: Option<char>,
}
impl Macros {
    pub(super) fn cancel(&mut self) -> bool {
        self.draft.take().is_some()
    }
    pub(super) fn recording(&self) -> Option<char> {
        self.draft.as_ref().map(|d| d.0)
    }
    fn start(&mut self, key: char) {
        let name = key.to_ascii_lowercase();
        let tape = if key.is_ascii_uppercase() {
            self.saved.get(&name).cloned()
        } else {
            None
        };
        self.draft = Some((name, tape.unwrap_or_default()));
    }
    fn stop(&mut self) {
        if let Some((name, tape)) = self.draft.take() {
            if tape.steps.is_empty() {
                self.saved.remove(&name);
            } else {
                self.saved.insert(name, tape);
            }
        }
    }
    fn record(&mut self, step: Step) {
        if let Some((_, tape)) = &mut self.draft
            && !Arc::make_mut(tape).push(step)
        {
            self.cancel();
        }
    }

    pub(super) fn record_ex(&mut self, text: &str) {
        if self.draft.is_some() {
            self.record(Step::Ex(text.into()));
        }
    }

    // Resolve names at invocation time. Count calls too, so a tree of
    // repeated short tapes cannot bypass the total work bound.
    fn expanded(&self, name: char, count: usize) -> Option<Vec<Step>> {
        let mut path = self.recording().into_iter().collect::<Vec<_>>();
        let mut steps = Vec::new();
        let mut remaining = MAX_KEYS;
        self.expand(name, count, &mut path, &mut steps, &mut remaining)?;
        Some(steps)
    }

    fn expand(
        &self,
        name: char,
        count: usize,
        path: &mut Vec<char>,
        out: &mut Vec<Step>,
        remaining: &mut usize,
    ) -> Option<()> {
        let tape = self.saved.get(&name)?;
        if path.contains(&name) || tape.steps.is_empty() || count == 0 {
            return None;
        }
        *remaining = remaining.checked_sub(count.checked_mul(tape.steps.len())?)?;
        path.push(name);
        for _ in 0..count {
            for step in &tape.steps {
                match step {
                    Step::Call(target, n) => self.expand(*target, *n, path, out, remaining)?,
                    _ => out.push(step.clone()),
                }
            }
        }
        path.pop();
        Some(())
    }

    pub(super) fn details(&self) -> serde_json::Value {
        serde_json::json!({"recording":self.recording(),"last":self.last,
            "saved":self.saved.iter().map(|(name,t)|serde_json::json!({"name":name,"keys":t.steps.len()})).collect::<Vec<_>>()})
    }
    pub(super) fn hash(&self, hash: &mut Sha256) {
        hash.update([
            self.last.unwrap_or_default() as u8,
            self.saved.len() as u8,
            self.draft.is_some() as u8,
        ]);
        for (name, tape) in self
            .saved
            .iter()
            .chain(self.draft.iter().map(|(n, t)| (n, t)))
        {
            hash.update([*name as u8]);
            hash.update(tape.steps.len().to_le_bytes());
            for step in &tape.steps {
                let step = match step {
                    Step::Ex(text) => {
                        hash.update([1]);
                        hash.update(Sha256::digest(text.as_bytes()));
                        continue;
                    }
                    Step::Call(name, count) => {
                        hash.update([2, *name as u8]);
                        hash.update(count.to_le_bytes());
                        continue;
                    }
                    Step::Input(input) => input,
                };
                hash.update([0]);
                hash.update((step.key as u32).to_le_bytes());
                for value in [&step.literal, &step.inserted] {
                    hash.update([value.is_some() as u8]);
                    if let Some(value) = value {
                        hash.update(Sha256::digest(value.as_bytes()));
                    }
                }
            }
        }
    }
}

impl State {
    pub(super) fn apply(&mut self, s: &Source, key: char, literal: Option<&str>) -> Action {
        if literal.is_none()
            && !self.insert
            && key != '\x1b'
            && !self.registers.awaiting
            && self.registers.selected.is_none()
        {
            if self.pending == "q" {
                self.pending.clear();
                if !key.is_ascii_alphabetic() {
                    return Action::None;
                }
                self.macros.start(key);
                return cursor(s.0.cursor());
            }
            if self.pending.ends_with('@') {
                let pending = std::mem::take(&mut self.pending);
                let name = if key == '@' {
                    self.macros.last.unwrap_or_default()
                } else {
                    key.to_ascii_lowercase()
                };
                let digits = &pending[..pending.len() - 1];
                let count = if digits.is_empty() {
                    1
                } else {
                    digits.parse().unwrap_or(0)
                };
                if !self.macros.saved.contains_key(&name) || count == 0 {
                    self.macros.cancel();
                    return Action::None;
                }
                return Action::Macro(name, count);
            }
            if self.visual.is_none() && s.0.selected_range().is_empty() {
                if key == 'q' && self.pending.is_empty() {
                    if self.macros.recording().is_some() {
                        self.macros.stop();
                        return cursor(s.0.cursor());
                    }
                    self.pending.push(key);
                    return Action::None;
                }
                if key == '@' && self.pending.bytes().all(|b| b.is_ascii_digit()) {
                    // The count is stored in Call, not replayed as separate digits.
                    if let Some((_, tape)) = &mut self.macros.draft
                        && !self.pending.is_empty()
                    {
                        let tape = Arc::make_mut(tape);
                        let len = tape.steps.len().saturating_sub(self.pending.len());
                        if tape.steps[len..]
                            .iter()
                            .map(|step| match step {
                                Step::Input(input) => input.key,
                                _ => '\0',
                            })
                            .eq(self.pending.chars())
                        {
                            tape.steps.truncate(len);
                        } else {
                            self.macros.cancel();
                        }
                    }
                    self.pending.push(key);
                    return Action::None;
                }
            }
        }
        let finishing = self.insert && key == '\x1b';
        let action = self.apply_single(s, key, literal);
        if self.macros.draft.is_some() {
            let inserted = if finishing {
                self.last_edit.as_ref().and_then(|c| c.inserted.clone())
            } else {
                None
            };
            let valid = (!finishing || inserted.is_some())
                && match action {
                    Action::Select(..) | Action::Replace(..) => true,
                    Action::None => self.waiting(),
                    _ => false,
                };
            if valid {
                self.macros.record(Step::Input(Input {
                    key,
                    literal: literal.map(Arc::from),
                    inserted,
                }));
            } else {
                self.macros.cancel();
            }
        }
        action
    }

    pub(super) fn play(
        &mut self,
        editor: &Entity<EditorState>,
        workspace: &vault::Workspace,
        live: &live::Index,
        (name, count): (char, usize),
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Option<Action> {
        let steps = self.macros.expanded(name, count)?;
        let field = editor.read(cx);
        let first = field.visible_start();
        let start = field.cursor();
        if field.text().len() > MAX_NOTE || start < first || !field.selected_range().is_empty() {
            return None;
        }
        let original = field.value();
        let scratch = cx.new(|cx| settings::EditorDisplay::from(workspace).build(w, cx));
        scratch.update(cx, |field, cx| {
            field.set_value(original.clone(), w, cx);
            if first > 0 {
                field.set_hidden_prefix(Some(gpui_component::input::FoldRange::new(0, first)), cx);
            }
            field.set_selections(vec![(start..start, false)], cx);
        });
        if scratch.read(cx).value() != original || scratch.read(cx).visible_start() != first {
            return None;
        }
        let mut next = self.clone();
        next.snapshot = None;
        next.column = None;
        let mut budget = 32usize * 1024 * 1024;
        // Scratch operations must never also append to the outer recording.
        let draft = next.macros.draft.take();
        for step in &steps {
            let field = scratch.read(cx);
            budget = budget.checked_sub(field.text().len())?;
            if field.text().len() > MAX_NOTE || field.visible_start() != first {
                return None;
            }
            let action = match step {
                Step::Call(..) => return None,
                Step::Ex(text) => {
                    if next.waiting() || next.insert {
                        return None;
                    }
                    next.ex_command(&Source(field, workspace, live), text)
                        .ok()?
                }
                Step::Input(step) => {
                    if let Some(input) = &step.inserted {
                        if !next.insert || step.key != '\x1b' {
                            return None;
                        }
                        let at = field.cursor();
                        if !input.is_empty() {
                            simulate(
                                &scratch,
                                at..at,
                                input.to_string(),
                                at + input.len(),
                                first,
                                w,
                                cx,
                            )?;
                        }
                    }
                    let source = Source(scratch.read(cx), workspace, live);
                    next.apply_single(&source, step.key, step.literal.as_deref())
                }
            };
            let source = Source(scratch.read(cx), workspace, live);
            match action {
                Action::None if next.waiting() => (),
                Action::Select(range, backward)
                    if range.start >= first && range.end <= source.last() =>
                {
                    scratch.update(cx, |field, cx| {
                        field.set_selections(vec![(range, backward)], cx)
                    });
                }
                Action::Replace(range, text, at) => {
                    simulate(&scratch, range, text, at, first, w, cx)?
                }
                _ => return None,
            }
            next.remember(scratch.read(cx));
        }
        let field = scratch.read(cx);
        if next.insert
            || next.waiting()
            || next.visual.is_some()
            || !field.selected_range().is_empty()
            || field.cursor() < first
        {
            return None;
        }
        let action = difference(&original, &field.value(), field.cursor(), first)?;
        next.marks = self.marks.clone();
        next.macros.draft = draft;
        next.macros.record(Step::Call(name, count));
        next.macros.last = Some(name);
        *self = next;
        Some(action)
    }
}

fn simulate(
    editor: &Entity<EditorState>,
    range: Range<usize>,
    text: String,
    at: usize,
    first: usize,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> Option<()> {
    let edit = vault::FormatEdit {
        range,
        text,
        selections: vec![],
    };
    let field = editor.read(cx);
    if edit.range.start < first
        || at < first
        || field
            .text()
            .len()
            .checked_sub(edit.range.len())?
            .checked_add(edit.text.len())?
            > MAX_NOTE
        || !edit.body_only(&field.value())
    {
        return None;
    }
    editor
        .update(cx, |field, cx| {
            field.replace_exact_selection_edit(edit.range, edit.text, vec![(at..at, false)], w, cx)
        })
        .then_some(())
}

fn difference(before: &str, after: &str, at: usize, first: usize) -> Option<Action> {
    if before == after {
        return Some(cursor(at));
    }
    let start: usize = before
        .chars()
        .zip(after.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let tail: usize = before[start..]
        .chars()
        .rev()
        .zip(after[start..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let edit = vault::FormatEdit {
        range: start..before.len() - tail,
        text: after[start..after.len() - tail].into(),
        selections: vec![],
    };
    (start >= first && edit.body_only(before)).then_some(Action::Replace(edit.range, edit.text, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_append_keeps_old_macro() {
        let mut macros = Macros::default();
        let step = Step::Input(Input {
            key: 'x',
            literal: None,
            inserted: None,
        });
        macros.start('a');
        assert!(Arc::make_mut(&mut macros.draft.as_mut().unwrap().1).push(step.clone()));
        macros.stop();
        macros.start('A');
        assert!(Arc::make_mut(&mut macros.draft.as_mut().unwrap().1).push(step));
        assert_eq!(macros.draft.as_ref().unwrap().1.steps.len(), 2);
        macros.cancel();
        assert_eq!(macros.saved[&'a'].steps.len(), 1);
    }

    #[test]
    fn nested_recording_resolves_current_tape_and_limits_whole_call_tree() {
        let mut macros = Macros::default();
        macros.start('a');
        macros.record_ex("s/old/new/g");
        macros.stop();
        macros.start('b');
        macros.record(Step::Call('a', 2));
        macros.record_ex("join");
        macros.stop();
        let steps = macros.expanded('b', 2).unwrap();
        assert_eq!(steps.len(), 6);
        for (i, step) in steps.iter().enumerate() {
            let Step::Ex(text) = step else { panic!() };
            assert_eq!(
                text.as_ref(),
                if i % 3 == 2 { "join" } else { "s/old/new/g" }
            );
        }
        assert!(macros.expanded('b', MAX_KEYS / 4).is_some());
        assert!(macros.expanded('b', MAX_KEYS / 4 + 1).is_none());
        assert!(macros.expanded('b', usize::MAX).is_none());
        macros.start('a');
        assert!(macros.expanded('b', 1).is_none());
        macros.record_ex("sort");
        macros.stop();
        assert!(matches!(&macros.expanded('b', 1).unwrap()[0],Step::Ex(s) if s.as_ref()=="sort"));
        macros.start('a');
        macros.stop();
        assert!(macros.expanded('b', 1).is_none());
    }

    #[test]
    fn recursive_macro_is_rejected_before_playback() {
        let mut macros = Macros::default();
        for (name, target) in [('a', 'b'), ('b', 'c'), ('c', 'a')] {
            macros.start(name);
            macros.record(Step::Call(target, 1));
            macros.stop();
        }
        assert!(macros.expanded('a', 1).is_none());
    }

    #[test]
    fn combined_macro_edit_keeps_unicode_and_frontmatter() {
        let header = "---\na: 1\n---\n";
        let before = format!("{header}🐈а\nб!");
        let after = format!("{header}🐈ёж\nя!");
        let Some(Action::Replace(range, text, at)) =
            difference(&before, &after, header.len(), header.len())
        else {
            panic!()
        };
        assert_eq!(&before[range], "а\nб");
        assert_eq!(text, "ёж\nя");
        assert_eq!(at, header.len());
        assert!(difference(&before, &before.replace("a: 1", "a: 2"), at, 0).is_none());
    }
}
