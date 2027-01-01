//! Rename a plain heading and its local fragment destinations in one buffer edit.
type HeadingEdits = (Vec<(Range<usize>, String)>, Vec<String>);

use super::*;
use crate::{defined_links::Defined, link_format::encode_trail};

pub(super) fn links(src: &str) -> Vec<crate::defined_links::Link<'_>> {
    let visible = references::mask_code(src);
    let base = src.len() - properties::body(src).len();
    Defined::parse(src)
        .merge(src, &visible, true)
        .into_iter()
        .filter(|(range, _, _)| range.start >= base)
        .collect()
}

pub(super) fn trail(headings: &[NavigationHeading], row: usize) -> Vec<&NavigationHeading> {
    let mut branch = Vec::new();
    for h in headings.iter().take_while(|h| h.row <= row) {
        branch.truncate(h.depth);
        branch.push(h);
    }
    branch
}

impl Vault {
    fn rename_target(
        src: &str,
        selections: &[(Range<usize>, bool)],
    ) -> Result<(Vec<NavigationHeading>, usize, Range<usize>)> {
        let [(range, _)] = selections else {
            return Err("Оставьте один курсор в заголовке".into());
        };
        let selected = src.get(range.clone()).ok_or("Недопустимое выделение")?;
        templates::check_body_position(src, range.start)?;
        if selected.contains('\n') {
            return Err("Выделите только одну строку заголовка".into());
        }
        let row = src[..range.start].bytes().filter(|&b| b == b'\n').count();
        let before = references::navigation_outline(src);
        let index = before
            .binary_search_by_key(&row, |h| h.row)
            .map_err(|_| "Поставьте курсор на строку заголовка")?;
        let heading = &before[index];
        if heading.nested {
            return Err("Для переименования выберите заголовок вне цитаты или списка".into());
        }
        let old = &heading.title;
        if old.is_empty()
            || heading.source_title != *old
            || heading.underline.is_some_and(|n| n != row + 1)
            || references::block_id(old).is_some()
        {
            return Err("Выберите простой однострочный заголовок без разметки".into());
        }
        let line_start = src[..range.start].rfind('\n').map_or(0, |p| p + 1);
        let line = src[line_start..].lines().next().ok_or("Нет заголовка")?;
        let title = if heading.underline.is_some() {
            line.trim()
        } else {
            let (_, tail) = references::heading(line.trim_start()).ok_or("Заголовок изменился")?;
            references::atx_title(tail)
        };
        if title != old {
            return Err("Нельзя изменить скрытую часть заголовка".into());
        }
        let start = title.as_ptr() as usize - src.as_ptr() as usize;
        let title_range = start..start + title.len();
        Ok((before, index, title_range))
    }

    pub fn heading_rename_target(
        src: &str,
        selections: &[(Range<usize>, bool)],
    ) -> Result<(usize, String)> {
        let (headings, index, _) = Self::rename_target(src, selections)?;
        Ok((headings[index].row, headings[index].title.clone()))
    }

    pub fn rename_local_heading(
        &self,
        path: &str,
        src: &str,
        selections: &[(Range<usize>, bool)],
        value: &str,
    ) -> Result<FormatEdit> {
        self.edit_heading(path, src, selections, value, None)
    }

    pub(crate) fn edit_heading(
        &self,
        path: &str,
        src: &str,
        selections: &[(Range<usize>, bool)],
        value: &str,
        mut details: Option<&mut Vec<String>>,
    ) -> Result<FormatEdit> {
        let name = value.trim();
        if name.is_empty()
            || name.chars().count() > 512
            || name.chars().any(char::is_control)
            || name.contains(['|', '[', ']', '\\'])
            || name.starts_with('^')
            || name.contains("%%")
            || references::block_id(name).is_some()
        {
            return Err("Нужно однострочное название без разметки, до 512 символов".into());
        }
        let (before, index, title_range) = Self::rename_target(src, selections)?;
        let start = title_range.start;
        let old = &before[index].title;
        let title = &src[title_range.clone()];
        if name == old {
            return Ok(FormatEdit {
                range: title_range.clone(),
                text: title.to_owned(),
                selections: vec![(title_range, false)],
            });
        }
        let mut renamed = src.to_owned();
        renamed.replace_range(title_range.clone(), name);
        let after = references::navigation_outline(&renamed);
        if after.len() != before.len()
            || before.iter().zip(&after).enumerate().any(|(i, (a, b))| {
                a.row != b.row
                    || a.nested != b.nested
                    || a.depth != b.depth
                    || a.end != b.end
                    || a.level != b.level
                    || a.underline != b.underline
                    || if i == index {
                        b.title != name || b.source_title != name
                    } else {
                        a.title != b.title
                    }
            })
        {
            return Err("Новое название меняет разметку заметки".into());
        }
        let (mut changes, expected) =
            self.heading_changes(path, path, src, &before, &after, index)?;
        changes.push((title_range, name.to_owned()));
        changes.sort_by_key(|(r, _)| r.start);
        let begin = changes[0].0.start;
        let mut cursor = begin;
        let mut text = String::new();
        let mut selection = start;
        let mut line = 1;
        let mut counted = 0;
        for (r, replacement) in changes {
            text.push_str(
                src.get(cursor..r.start)
                    .ok_or("Пересечение ссылок и заголовка")?,
            );
            if let Some(log) = details.as_mut() {
                line += src[counted..r.start]
                    .bytes()
                    .filter(|&b| b == b'\n')
                    .count();
                counted = r.start;
                if r.start != start {
                    log.push(format!(
                        "{path} · {line} · #{} → #{replacement}",
                        &src[r.clone()]
                    ));
                }
            }
            if r.start == start {
                selection = begin + text.len();
            }
            text.push_str(&replacement);
            cursor = r.end;
        }
        let edit = FormatEdit {
            range: begin..cursor,
            text,
            selections: vec![(selection..selection + name.len(), false)],
        };
        if !edit.body_only(src) {
            return Err("Изменение затрагивает YAML".into());
        }
        let mut final_text = src.to_owned();
        final_text.replace_range(edit.range.clone(), &edit.text);
        let check = references::navigation_outline(&final_text);
        if check != after
            || !links(&final_text)
                .iter()
                .map(|(_, _, raw)| *raw)
                .eq(expected.iter().map(String::as_str))
        {
            return Err("После переименования меняется разбор ссылок или заголовков".into());
        }
        Ok(edit)
    }

    pub(crate) fn heading_changes(
        &self,
        path: &str,
        target_path: &str,
        src: &str,
        before: &[NavigationHeading],
        after: &[NavigationHeading],
        index: usize,
    ) -> Result<HeadingEdits> {
        let row = before[index].row;
        let old = &before[index].title;
        let name = after[index].title.as_str();
        let mut changes = Vec::new();
        let mut expected = Vec::new();
        let old_key = references::heading_key(old);
        let new_key = references::heading_key(name);
        let mut work = 0usize;
        for (span, at, raw) in links(src) {
            expected.push(raw.to_string());
            let addr = references::address(raw);
            let Some((file, fragment)) = addr.split_once('#') else {
                continue;
            };
            if fragment.starts_with('^')
                || fragment.starts_with("%5E")
                || fragment.starts_with("%5e")
            {
                continue;
            }
            let Some(parts) = references::heading_fragment_parts(fragment) else {
                continue;
            };
            let decoded = references::heading_key(
                percent_encoding::percent_decode_str(fragment)
                    .decode_utf8_lossy()
                    .trim(),
            );
            if !parts
                .iter()
                .chain([&decoded])
                .any(|p| p == &old_key || p == &new_key)
            {
                continue;
            }
            if file.is_empty() && path != target_path {
                continue;
            }
            if !file.is_empty() {
                let targets = self.link_targets(path, file);
                if !targets.iter().any(|p| p == target_path) {
                    continue;
                }
                if targets.len() != 1 {
                    return Err("Неоднозначная ссылка на заметку".into());
                }
            }
            work = work.saturating_add(before.len());
            if work > 2_000_000 {
                return Err("Слишком много ссылок для переименования в редакторе".into());
            }
            let target = references::navigation_range(before, fragment);
            let unchanged = references::navigation_range(after, fragment);
            let Some(target) = target else {
                if unchanged.is_some() {
                    return Err("Название перехватывает ранее неразрешённую ссылку".into());
                }
                continue;
            };
            let branch = trail(before, target.start);
            let direct = parts.len() <= 64
                && parts.len() <= branch.len()
                && branch.iter().rev().zip(parts.iter().rev()).all(|(h, p)| {
                    references::heading_key(&h.title) == *p
                        || references::heading_key(&h.source_title) == *p
                });
            let used = if direct { parts.len() } else { 1 };
            let Some(component) = branch[branch.len() - used..]
                .iter()
                .position(|h| h.row == row)
            else {
                if unchanged != Some(target) {
                    return Err("Новое название изменит переход по другой ссылке".into());
                }
                continue;
            };
            let wiki = src[span].starts_with("[[");
            let replacement = encode_trail([name], !wiki);
            let mut pieces: Vec<_> = if direct {
                fragment.split('#').collect()
            } else {
                vec![fragment]
            };
            pieces[component] = &replacement;
            let fragment = pieces.join("#");
            if references::navigation_range(after, &fragment) != Some(target) {
                return Err("Ссылка с новым названием ведёт к другому разделу".into());
            }
            let pos = at + file.len() + 1;
            if src.get(pos..at + addr.len()) == Some(fragment.as_str()) {
                continue;
            }
            changes.push((pos..at + addr.len(), fragment.clone()));
            *expected.last_mut().unwrap() = format!("{file}#{fragment}{}", &raw[addr.len()..]);
        }
        Ok((changes, expected))
    }

    pub(crate) fn rewrite_heading_references(
        &self,
        note: &Note,
        target_path: &str,
        before: &[NavigationHeading],
        after: &[NavigationHeading],
        index: usize,
    ) -> Result<Option<(String, Vec<String>)>> {
        let src = &note.text;
        if !src.contains('#') {
            return Ok(None);
        }
        let (mut changes, expected) =
            self.heading_changes(&note.path, target_path, src, before, after, index)?;
        if changes.is_empty() {
            return Ok(None);
        }
        changes.sort_by_key(|(r, _)| r.start);
        let mut output = String::new();
        let mut details = Vec::new();
        let mut cursor = 0;
        let mut line = 1;
        for (span, text) in changes {
            let prefix = src.get(cursor..span.start).ok_or("Пересечение ссылок")?;
            output.push_str(prefix);
            line += prefix.bytes().filter(|&b| b == b'\n').count();
            details.push(format!(
                "{} · {} · #{} → #{}",
                note.path,
                line,
                &src[span.clone()],
                text
            ));
            output.push_str(&text);
            cursor = span.end;
        }
        output.push_str(&src[cursor..]);
        let old = references::navigation_outline(src);
        let new = references::navigation_outline(&output);
        if properties::body(&output).len() + (src.len() - properties::body(src).len())
            != output.len()
            || old.len() != new.len()
            || old.iter().zip(&new).any(|(a, b)| {
                a.row != b.row
                    || a.nested != b.nested
                    || a.depth != b.depth
                    || a.end != b.end
                    || a.level != b.level
                    || a.title != b.title
            })
            || !links(&output)
                .iter()
                .map(|(_, _, raw)| *raw)
                .eq(expected.iter().map(String::as_str))
        {
            return Err("Изменение нарушит структуру заметки или разбор ссылок".into());
        }
        Ok(Some((output, details)))
    }
}
