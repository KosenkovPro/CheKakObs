use super::rename_heading::{links as destinations, trail};
use super::*;
use crate::link_format::encode_trail;

#[derive(Clone, Copy, Debug, Default)]
pub struct SectionDrop {
    pub match_level: bool,
    pub update_local_links: bool,
}

impl From<bool> for SectionDrop {
    fn from(match_level: bool) -> Self {
        Self {
            match_level,
            ..Self::default()
        }
    }
}

// The drag permutation counts movable headings only. Match each nested
// heading by its offset from the end of the preceding movable heading.
// This also handles a Setext heading converted to ATX during the drop.
fn navigation_order(
    before: &[NavigationHeading],
    after: &[NavigationHeading],
    order: SectionOrder,
) -> Result<Vec<usize>> {
    let invalid = "Перенос меняет структуру вложенных заголовков";
    if before.len() != after.len() {
        return Err(invalid.into());
    }
    let roots: Vec<_> = after
        .iter()
        .enumerate()
        .filter_map(|(i, h)| (!h.nested).then_some(i))
        .collect();
    let mut ordinal = 0;
    let mut base = None;
    let mut mapping = Vec::with_capacity(before.len());
    for (i, h) in before.iter().enumerate() {
        let target = if !h.nested {
            let j = *roots.get(order.remap(ordinal)).ok_or(invalid)?;
            ordinal += 1;
            base = Some((i, j));
            j
        } else if let Some((a, b)) = base {
            let j = b + (i - a);
            let relative = h.row - before[a].underline.unwrap_or(before[a].row);
            if after
                .get(j)
                .is_none_or(|v| v.row != after[b].underline.unwrap_or(after[b].row) + relative)
            {
                return Err(invalid.into());
            }
            j
        } else {
            // The preamble before the first movable section stays in place.
            if after[i].row != h.row {
                return Err(invalid.into());
            }
            i
        };
        let dest = &after[target];
        if dest.nested != h.nested
            || dest.title != h.title
            || dest.source_title != h.source_title
            || (h.nested
                && (dest.level != h.level || dest.underline.is_some() != h.underline.is_some()))
        {
            return Err(invalid.into());
        }
        mapping.push(target);
    }
    Ok(mapping)
}

impl Vault {
    /// Resolve against the original outline, then follow heading identity through
    /// the permutation. Link offsets belong to the already moved buffer.
    pub fn plan_outline_drop(
        &self,
        path: &str,
        text: &str,
        from: usize,
        onto: usize,
        options: SectionDrop,
    ) -> Result<SectionReorder> {
        let mut plan = plan_section_drop(text, from, onto, options.match_level)?;
        if !options.update_local_links {
            return Ok(plan);
        }
        let before = navigation_outline(text);
        let mut moved = text.to_owned();
        moved.replace_range(plan.edit.range.clone(), &plan.edit.text);
        let after = &navigation_outline(&moved);
        let mapping = navigation_order(&before, after, plan.order)?;
        let mut changes = Vec::new();
        let mut expected = Vec::new();
        let mut work = 0usize;
        let mut bytes = 0usize;
        for (span, at, raw) in destinations(&moved) {
            expected.push(raw.to_owned());
            let addr = references::address(raw);
            let Some((file, fragment)) = addr.split_once('#') else {
                continue;
            };
            if fragment.is_empty()
                || fragment.starts_with('^')
                || fragment.starts_with("%5E")
                || fragment.starts_with("%5e")
            {
                continue;
            }
            if !file.is_empty() {
                let targets = self.link_targets(path, file);
                if !targets.iter().any(|p| p == path) {
                    continue;
                }
                if targets.len() != 1 {
                    return Err("Неоднозначная ссылка на заметку".into());
                }
            }
            work = work.saturating_add(before.len());
            if work > 2_000_000 {
                return Err("Слишком много ссылок для обновления при переносе".into());
            }
            let next = references::navigation_range(after, fragment).map(|r| r.start);
            let Some(old) = references::navigation_range(&before, fragment) else {
                if next.is_some() {
                    return Err("Перенос перехватывает неразрешённую ссылку".into());
                }
                continue;
            };
            let index = before
                .binary_search_by_key(&old.start, |h| h.row)
                .map_err(|_| "Не найден исходный заголовок")?;
            let dest = &after[mapping[index]];
            let unique = references::unique_navigation_row(&before, fragment) == Some(old.start);
            if next == Some(dest.row)
                && (!unique || references::unique_navigation_row(after, fragment) == next)
            {
                continue;
            }
            if !unique {
                return Err("Перенос изменит цель неоднозначной ссылки".into());
            }
            let wiki = moved[span].starts_with("[[");
            let branch = trail(after, dest.row);
            let mut candidate = encode_trail(branch.iter().map(|h| h.title.as_str()), !wiki);
            if wiki {
                candidate = candidate
                    .replace('|', "%7C")
                    .replace('[', "%5B")
                    .replace(']', "%5D");
            }
            if references::unique_navigation_row(after, &candidate) != Some(dest.row)
                || references::navigation_range(after, &candidate).map(|r| r.start)
                    != Some(dest.row)
            {
                return Err("Не удалось однозначно сохранить ссылку на раздел".into());
            }
            bytes = bytes.saturating_add(candidate.len());
            if bytes > 4 * 1024 * 1024 {
                return Err("Слишком большой объём обновляемых ссылок".into());
            }
            *expected.last_mut().unwrap() = format!("{file}#{candidate}{}", &raw[addr.len()..]);
            changes.push((at + file.len() + 1..at + addr.len(), candidate));
        }
        if changes.is_empty() {
            return Ok(plan);
        }
        changes.sort_by_key(|(r, _)| r.start);
        let start = plan.edit.range.start.min(changes[0].0.start);
        let mut output = String::new();
        let mut cursor = 0;
        for (range, value) in changes {
            output.push_str(moved.get(cursor..range.start).ok_or("Пересечение ссылок")?);
            output.push_str(&value);
            cursor = range.end;
        }
        output.push_str(&moved[cursor..]);
        if &navigation_outline(&output) != after
            || !destinations(&output)
                .iter()
                .map(|(_, _, s)| *s)
                .eq(expected.iter().map(String::as_str))
        {
            return Err("Обновление ссылок изменит структуру заметки".into());
        }
        let suffix = (text.len() - plan.edit.range.end).min(moved.len() - cursor);
        plan.edit.range = start..text.len() - suffix;
        plan.edit.text = output[start..output.len() - suffix].to_owned();
        let at = output
            .split_inclusive('\n')
            .take(plan.row)
            .map(str::len)
            .sum::<usize>();
        plan.edit.selections = vec![(at..at, false)];
        if !plan.edit.body_only(text) {
            return Err("Нельзя менять YAML при переносе".into());
        }
        Ok(plan)
    }
}
