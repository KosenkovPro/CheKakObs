use super::{CardDraft, CardPlan, Cursor, Result, Vault};
use std::sync::Arc;

/// One-based physical line, byte position in decoded JSON text.
pub struct CardTask {
    pub line: usize,
    pub done: bool,
    marker: usize,
}

impl CardTask {
    pub fn caption<'a>(&self, text: &'a str) -> &'a str {
        text.get(self.marker + 2..)
            .and_then(|s| s.lines().next())
            .unwrap_or("")
            .trim()
    }
}

#[derive(Default, Clone)]
pub struct CardTasks {
    source: Option<blake3::Hash>,
    rows: Arc<[CardTask]>,
}

impl CardTasks {
    pub(crate) fn parse(text: &str) -> Self {
        if !["[ ]", "[x]", "[X]"].iter().any(|s| text.contains(s)) {
            return Self::default();
        }
        // Never derive write positions from a truncated card or rendered label.
        let (source, _) = crate::delimiters::project(text);
        let visible = crate::references::mask_code(&source);
        let mut rows = Vec::new();
        for (row, line, column, status) in crate::reading::task_rows(&source, &visible) {
            if !matches!(status, ' ' | 'x' | 'X') {
                continue;
            }
            let marker = line.as_ptr() as usize - source.as_ptr() as usize + column;
            if text.as_bytes().get(marker) == Some(&(status as u8)) {
                rows.push(CardTask {
                    line: row + 1,
                    done: status != ' ',
                    marker,
                });
            }
        }
        Self {
            source: Some(blake3::hash(text.as_bytes())),
            rows: rows.into(),
        }
    }

    pub fn rows(&self) -> &[CardTask] {
        &self.rows
    }

    pub fn get(&self, line: usize) -> Option<&CardTask> {
        self.rows
            .binary_search_by_key(&line, |r| r.line)
            .ok()
            .map(|i| &self.rows[i])
    }
}

impl Vault {
    pub fn plan_card_task(
        &self,
        draft: &CardDraft,
        index: &CardTasks,
        line: usize,
        checked: bool,
    ) -> Result<CardPlan> {
        let task = index.get(line).ok_or("Задача не найдена")?;
        let text = draft.text();
        if draft.is_group()
            || task.done == checked
            || Some(blake3::hash(text.as_bytes())) != index.source
        {
            return Err("Карточка или состояние задачи изменились".into());
        }
        let raw = self.read_canvas_revision(&draft.path, &draft.rev)?;
        let (cursor, mut expected) = Cursor::parse(&raw, "nodes", [draft.index].into())?;
        let node = expected["nodes"]
            .get_mut(draft.index)
            .ok_or("Нет карточки")?;
        if node["type"] != "text" || node["id"] != draft.id || node["text"] != text {
            return Err("Карточка изменилась".into());
        }
        let span = cursor
            .spans
            .get(&(draft.index, "text".into()))
            .ok_or("Нет текста")?;
        // Walk the already validated JSON string alongside the decoded prefix.
        // Preserve the original escapes and whitespace even within this field.
        let token = &raw[span.clone()];
        let mut at = 1;
        for c in text[..task.marker].chars() {
            at += match token.as_bytes().get(at) {
                Some(b'\\') if token.as_bytes().get(at + 1) == Some(&b'u') => 6 * c.len_utf16(),
                Some(b'\\') => 2,
                Some(_) => c.len_utf8(),
                None => return Err("Нет позиции флажка".into()),
            };
        }
        let status = if checked { "x" } else { " " };
        let (width, replacement) = match token.as_bytes().get(at) {
            Some(b'\\') => (6, if checked { r"\u0078" } else { r"\u0020" }),
            Some(b' ' | b'x' | b'X') => (1, status),
            _ => return Err("Нет флажка".into()),
        };
        if at + width >= token.len() {
            return Err("Нет конца строки".into());
        }
        let mut next = text.to_owned();
        next.replace_range(task.marker..task.marker + 1, status);
        node["text"] = next.into();
        let mut chars = task.caption(text).chars();
        let mut caption = chars.by_ref().take(200).collect::<String>();
        if chars.next().is_some() {
            caption.push('…')
        }
        let before = &text[task.marker..task.marker + 1];
        let review = format!("Строка {line} · [{before}] → [{status}] {caption}");
        let start = span.start + at;
        let mut plan = cursor.finish(
            &draft.path,
            &draft.rev,
            vec![(start..start + width, replacement.to_owned())],
            expected,
            review,
        )?;
        plan.targets
            .push(crate::CanvasMatch::Node(draft.id.clone()));
        Ok(plan)
    }
}
