use super::*;
use std::fmt::Write;
use std::ops::Range;

pub struct CanvasTextPatch {
    pub edge: bool,
    pub index: usize,
    pub id: String,
    pub before: String,
    pub spans: Vec<Range<usize>>,
}

impl Vault {
    /// Replace literal spans in existing string fields, preserving other JSON bytes.
    pub fn plan_canvas_replacements(
        &self,
        path: &str,
        rev: &str,
        patches: &[CanvasTextPatch],
        replacement: &str,
    ) -> Result<CardPlan> {
        if replacement.len() > 4096 || replacement.contains(['\0', '\r', '\n']) {
            return Err("Введите замену одной строкой до 4096 байт".into());
        }
        let raw = self.read_canvas_revision(path, rev)?;
        let (mut cursor, mut expected) = Cursor::parse(&raw, "replace", HashSet::new())?;
        let mut edits = Vec::new();
        let mut review = String::new();
        let mut count = 0usize;
        let mut changed = 0usize;
        let mut budget = LIMIT;
        for patch in patches {
            let group = if patch.edge { "edges" } else { "nodes" };
            let node = expected[group]
                .get_mut(patch.index)
                .ok_or("Объект холста исчез")?;
            let key = match (patch.edge, node["type"].as_str()) {
                (true, _) | (false, Some("group")) => "label",
                (false, Some("text")) => "text",
                _ => return Err("Выберите только текст или подписи".into()),
            };
            let old = &patch.before;
            if patch.spans.is_empty() || node["id"] != patch.id || node[key] != *old {
                return Err("Содержимое холста изменилось".into());
            }
            let mut next = String::new();
            let mut at = 0;
            let mut changes = 0;
            for span in &patch.spans {
                let found = old
                    .get(span.clone())
                    .filter(|s| !s.is_empty())
                    .ok_or("Неверное совпадение")?;
                if found.contains(['\r', '\n']) || count >= 10_000 {
                    return Err("Уточните поиск".into());
                }
                next.push_str(old.get(at..span.start).ok_or("Пересечение совпадений")?);
                next.push_str(replacement);
                if next.len() > budget {
                    return Err("Холст больше 8 МиБ".into());
                }
                at = span.end;
                count += 1;
                changes += usize::from(found != replacement);
            }
            next.push_str(&old[at..]);
            if changes == 0 {
                continue;
            }
            if key == "label"
                && (next.trim() != next
                    || (!patch.edge && next.is_empty())
                    || next.chars().count() > 256
                    || next.chars().any(char::is_control))
            {
                return Err("Проверьте длину и пробелы в подписях и названиях групп".into());
            }
            if key == "text"
                && (next.contains('\0')
                    || (old.contains('\r')
                        && (old.replace("\r\n", "\n").contains('\r')
                            || old.matches("\r\n").count() != old.matches('\n').count())))
            {
                return Err("Неподдерживаемый текст или неоднородные окончания строк".into());
            }
            let index = patch.index * 2 + usize::from(patch.edge);
            let span = cursor
                .spans
                .remove(&(index, key.into()))
                .ok_or("Проверьте поля холста")?;
            let json = serde_json::to_string(&next).map_err(err)?;
            budget = budget.checked_sub(json.len()).ok_or("Холст больше 8 МиБ")?;
            writeln!(
                review,
                "{group}[{}] {key} · {changes}\n− {}\n+ {json}",
                serde_json::to_string(&patch.id).map_err(err)?,
                serde_json::to_string(old).map_err(err)?
            )
            .map_err(err)?;
            edits.push((span, json));
            node[key] = Value::String(next);
            changed += changes;
        }
        let token = format!("{} · {changed}/{count}\n{review}", edits.len());
        cursor.finish(path, rev, edits, expected, token)
    }
}
