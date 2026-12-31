use super::*;
use std::ops::Range;

pub(super) fn new_index(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

// Locate complete top-level flow mappings without serializing their contents.
// Quoted braces, nested filter objects and arrays belong to their parent.
pub(super) fn flow_items(raw: &str, begin: usize, end: usize) -> Result<Vec<Range<usize>>> {
    let bad = "Не удалось разделить представления в строке views";
    let mut items = Vec::new();
    let mut quote = None;
    let mut depth = 0usize;
    let mut start = begin;
    let mut chars = raw[begin + 1..end].char_indices().peekable();
    while let Some((offset, ch)) = chars.next() {
        let pos = begin + 1 + offset;
        match quote {
            Some('"') if ch == '\\' => {
                chars.next().ok_or(bad)?;
            }
            Some('\'') if ch == '\'' && chars.peek().is_some_and(|(_, c)| *c == '\'') => {
                chars.next();
            }
            Some(q) if ch == q => quote = None,
            Some(_) => (),
            None if ch == '{' => {
                if depth == 0 {
                    start = pos
                }
                depth += 1;
            }
            None if ch == '}' => {
                depth = depth.checked_sub(1).ok_or(bad)?;
                if depth == 0 {
                    items.push(start..pos + 1)
                }
            }
            None if depth == 0 && ch != ',' && !ch.is_whitespace() => return Err(bad.into()),
            None if matches!(ch, '\'' | '"') => quote = Some(ch),
            _ => (),
        }
    }
    if depth != 0 || quote.is_some() {
        return Err(bad.into());
    }
    Ok(items)
}

impl Vault {
    pub fn plan_base_move_view(
        &self,
        path: &str,
        doc: &Document,
        from: usize,
        to: usize,
    ) -> Result<RenamePlan> {
        self.plan_view_sequence(path, doc, from, Some(to))
    }

    pub fn plan_base_remove_view(&self, path: &str, doc: &Document) -> Result<RenamePlan> {
        let (_, index) = doc.origin.as_ref().ok_or("Нужен файл базы")?;
        self.plan_view_sequence(path, doc, *index, None)
    }

    fn plan_view_sequence(
        &self,
        path: &str,
        doc: &Document,
        from: usize,
        target: Option<usize>,
    ) -> Result<RenamePlan> {
        let (rev, _) = doc.origin.as_ref().ok_or("Нужен файл базы")?;
        let raw = &doc.source;
        if !self.is_base(path) || self.revision(path, raw.as_bytes()) != *rev || doc.table.is_err()
        {
            return Err("Обновите базу и откройте поддерживаемое представление".into());
        }
        Self::update_sequence(path, doc, from, target, rev)
    }

    pub fn plan_embedded_view(
        &self,
        path: &str,
        doc: &Document,
        index: usize,
        change: ViewChange<'_>,
        route: &[(String, String)],
    ) -> Result<(EmbeddedEdit, usize)> {
        if doc.table.is_err()
            || doc.revision != super::super::position_revision(&doc.source, index)
            || index >= doc.views.len()
            || doc.origin.as_ref().is_some_and(|(_, i)| *i != index)
        {
            return Err("Обновите представление базы".into());
        }
        let selected = match change {
            ViewChange::Add { name, kind } => {
                return self
                    .plan_embedded_add_view(path, doc, index, name, kind, route)
                    .map(|p| (p, doc.views.len()));
            }
            ViewChange::Rename(_) => index,
            ViewChange::Move(to) => to,
            ViewChange::Remove => index.min(doc.views.len().saturating_sub(2)),
        };
        let patch =
            self.plan_embedded_definition(path, doc, route, |target, rev| match change {
                ViewChange::Rename(name) => {
                    Self::named_view_update(target, &doc.source, rev, index, name, None)
                }
                ViewChange::Move(to) => Self::update_sequence(target, doc, index, Some(to), rev),
                ViewChange::Remove => Self::update_sequence(target, doc, index, None, rev),
                ViewChange::Add { .. } => unreachable!(),
            })?;
        Ok((patch, selected))
    }

    fn update_sequence(
        path: &str,
        doc: &Document,
        from: usize,
        target: Option<usize>,
        rev: &str,
    ) -> Result<RenamePlan> {
        let raw = &doc.source;
        let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        if raw.replace("\r\n", "\n").contains(['\r', '\0'])
            || (raw.contains("\r\n") && raw.matches('\n').count() != raw.matches("\r\n").count())
        {
            return Err("Для записи нужны единые окончания строк".into());
        }
        let mut expected: Value = parse(source)?;
        let original_fields = if target.is_none() {
            fields(&expected)
        } else {
            Vec::new()
        };
        let views = expected["views"].as_array_mut().ok_or("Нет списка views")?;
        let count = views.len();
        if count != doc.views.len()
            || from >= count
            || target.is_some_and(|to| to >= count)
            || count > 128
        {
            return Err(format!("Укажите позицию от 1 до {count}"));
        }
        if target == Some(from) {
            return Err("Порядок не изменился".into());
        }
        if target.is_none() && count <= 1 {
            return Err("В базе нужно оставить хотя бы одно представление".into());
        }
        let layout = view_layout(source)?;
        let flow = matches!(&layout, ViewLayout::Flow { .. });
        let ranges = match layout {
            ViewLayout::Block { items, end, .. } => (0..items.len())
                .map(|i| block_item(source, &items, end, i))
                .collect::<Result<Vec<_>>>()?,
            ViewLayout::Flow { begin, end } => flow_items(source, begin, end)?,
        };
        if ranges.len() != count {
            return Err("Не удалось определить границы всех представлений".into());
        }
        let Some(to) = target else {
            let removed = views.remove(from);
            let name = removed["name"]
                .as_str()
                .filter(|v| !v.trim().is_empty())
                .ok_or("Сначала задайте имя представления")?;
            if name != doc.views[from] {
                return Err("Обновите представление".into());
            }
            let fallback = from.min(count - 2);
            let next = if from + 1 < count { from + 1 } else { from - 1 };
            let mut range = ranges[from].clone();
            if flow {
                // Remove exactly one separator. Leave a possible trailing comma intact.
                if from + 1 < count {
                    range.end = ranges[from + 1].start;
                } else {
                    range.start = ranges[from - 1].end;
                }
            } else if range.end < source.len() {
                range.end += if source[range.end..].starts_with("\r\n") {
                    2
                } else {
                    1
                };
            } else {
                range.start = range
                    .start
                    .checked_sub(if source[..range.start].ends_with("\r\n") {
                        2
                    } else {
                        1
                    })
                    .ok_or("Не найдена граница удаляемого блока")?;
            }
            let bom = raw.len() - source.len();
            let bytes = range.start + bom..range.end + bom;
            let mut replacement = raw.clone();
            replacement.replace_range(bytes.clone(), "");
            if parse::<Value>(replacement.strip_prefix('\u{feff}').unwrap_or(&replacement))?
                != expected
            {
                return Err("Не удалось удалить только выбранное представление".into());
            }
            let extra = original_fields;
            return Ok(RenamePlan {
                remap: Some(PositionChange::Remove {
                    name: name.to_owned(),
                    index: from,
                    fallback,
                    bytes,
                }),
                path: path.into(),
                rev: rev.to_owned(),
                original: raw.clone(),
                replacement,
                old: format!("{} · {name}", from + 1),
                new: format!("{} · {}", fallback + 1, doc.views[next]),
                extra,
            });
        };
        let moved = views.remove(from);
        views.insert(to, moved);
        let mut replacement = String::with_capacity(raw.len());
        replacement.push_str(&raw[..raw.len() - source.len()]);
        let mut cursor = 0;
        for (i, slot) in ranges.iter().enumerate() {
            replacement.push_str(&source[cursor..slot.start]);
            let original = new_index(i, to, from);
            replacement.push_str(&source[ranges[original].clone()]);
            cursor = slot.end;
        }
        replacement.push_str(&source[cursor..]);
        if replacement.len() != raw.len()
            || replacement == *raw
            || parse::<Value>(replacement.strip_prefix('\u{feff}').unwrap_or(&replacement))?
                != expected
        {
            return Err("Нельзя переместить представление без изменения остальных данных".into());
        }
        let title = &doc.views[from];
        Ok(RenamePlan {
            remap: Some(PositionChange::Views { from, to }),
            path: path.into(),
            rev: rev.to_owned(),
            original: raw.clone(),
            replacement,
            extra: fields(&expected),
            old: format!("{} · {title}", from + 1),
            new: format!("{} · {title}", to + 1),
        })
    }
}
