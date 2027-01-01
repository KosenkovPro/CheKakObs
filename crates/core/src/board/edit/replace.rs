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

impl Vault {
    /// Resolve decoded Canvas fields back to JSON string literals by object
    /// identity, then run the ordinary semantic and opaque-field comparisons.
    pub(crate) fn patch_tag_fields(
        &self,
        path: &str,
        raw: &str,
        mut patch: impl FnMut(
            &str,
            &str,
            usize,
            Option<std::ops::Range<usize>>,
        ) -> Result<Option<String>>,
    ) -> Result<Option<(String, Vec<String>)>> {
        let board = self.decode_board(path, raw.as_bytes())?;
        let doc = self.canvas_document(path, &board, true);
        let (mut cursor, mut expected) = Cursor::parse(raw, "replace", HashSet::new())?;
        let edges: std::collections::HashMap<_, _> = board
            .edges
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.as_str(), i))
            .collect();
        let mut edits = Vec::new();
        let mut failure = None;
        doc.visit_canvas_fields(|target, normalized, original, bom| {
            if failure.is_some() {
                return;
            }
            let mut field = || -> Result<()> {
                let (group, index, edge) = match target {
                    crate::CanvasMatch::Node(id) => {
                        ("nodes", *board.index.get(id).ok_or("Нет карточки")?, false)
                    }
                    crate::CanvasMatch::Edge(id) => {
                        ("edges", *edges.get(id.as_str()).ok_or("Нет связи")?, true)
                    }
                };
                let node = &mut expected[group][index];
                let key = match (edge, node["type"].as_str()) {
                    (true, _) | (false, Some("group")) => "label",
                    (false, Some("text")) => "text",
                    _ => {
                        // Paths and URLs can be searchable, but are never tag edit targets.
                        if patch(normalized, original, bom, None)?.is_some() {
                            return Err("Нельзя менять адрес или путь карточки как тег".into());
                        }
                        return Ok(());
                    }
                };
                if node[key] != original {
                    return Err("Изменилось поле холста".into());
                }
                let span = cursor
                    .spans
                    .remove(&(index * 2 + usize::from(edge), key.into()))
                    .ok_or("Не удалось определить поле холста")?;
                let Some(next) = patch(normalized, original, bom, Some(span.clone()))? else {
                    return Ok(());
                };
                let value: String = serde_json::from_str(&next).map_err(err)?;
                if value.contains('\0')
                    || (key == "label"
                        && (value.trim() != value
                            || (!edge && value.is_empty())
                            || value.chars().count() > 256
                            || value.chars().any(char::is_control)))
                {
                    return Err("Проверьте длину и формат подписи Canvas".into());
                }
                node[key] = Value::String(value);
                edits.push((span, next));
                Ok(())
            };
            failure = field().err();
        });
        if let Some(e) = failure {
            return Err(e);
        }
        if edits.is_empty() {
            return Ok(None);
        }
        let plan = cursor.finish(path, &board.revision, edits, expected, String::new())?;
        self.decode_board(path, plan.replacement.as_bytes())?;
        let mut pages = Vec::new();
        for i in 0..plan.field_pages() {
            let mut page = String::new();
            for (_, _, _, part, _) in plan.field_page(i) {
                if !page.is_empty() {
                    page.push('\n');
                }
                page.push_str(part);
            }
            pages.push(page);
        }
        Ok(Some((plan.replacement, pages)))
    }
}
