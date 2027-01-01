use super::{FormatEdit, Range, Result, checked};

/// Only accept an empty container. A marker without following whitespace can
/// be a Setext underline or ordinary prose and must not be reinterpreted.
pub(super) fn continuation(line: &str, caret: usize) -> Result<String> {
    let msg = "Поставьте курсор на пустую строку или после маркера пустого пункта или цитаты";
    if line.len() > 256 || !line[caret..].trim_matches([' ', '\t']).is_empty() {
        return Err(msg.into());
    }
    let mut next = line.to_owned();
    let mut tail = line;
    while !tail.is_empty() {
        tail = tail.trim_start_matches([' ', '\t']);
        if tail.is_empty() {
            break;
        }
        if let Some(after) = tail.strip_prefix('>') {
            tail = after;
            continue;
        }
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        let marker = tail.as_bytes().get(digits).copied();
        if !matches!(
            (digits, marker),
            (0, Some(b'-' | b'+' | b'*')) | (1..=9, Some(b'.' | b')'))
        ) {
            return Err(msg.into());
        }
        let start = line.len() - tail.len();
        let width = digits + 1;
        tail = &tail[width..];
        if !tail.starts_with([' ', '\t']) {
            return Err(msg.into());
        }
        next.replace_range(start..start + width, &" ".repeat(width));
    }
    if line != next
        && pulldown_cmark::Parser::new(line)
            .any(|event| matches!(event, pulldown_cmark::Event::Rule))
    {
        return Err(msg.into());
    }
    Ok(next)
}

/// Insert a blank grid or a rectangular set of already escaped Markdown
/// fields. The original line ending after the selection stays in the source.
pub(super) fn insert(
    src: &str,
    selection: Range<usize>,
    height: usize,
    width: usize,
    data: Option<&[Vec<String>]>,
    converted_indent: Option<String>,
) -> Result<FormatEdit> {
    let start = src[..selection.start].rfind('\n').map_or(0, |i| i + 1);
    let (end, prefix, next) = if let Some(indent) = converted_indent {
        (selection.end, &src[start..selection.start], indent)
    } else {
        let end = src[start..]
            .find(['\r', '\n'])
            .map_or(src.len(), |i| start + i);
        if selection.end > end {
            return Err("Поставьте курсор на одну пустую строку".into());
        }
        let line = &src[start..end];
        let next = continuation(line, selection.start - start)?;
        (end, line, next)
    };
    let nl = if src.contains("\r\n") { "\r\n" } else { "\n" };
    let mut text = String::new();
    let previous = src[..start].lines().next_back().unwrap_or_default();
    if prefix == next
        && !previous.trim().is_empty()
        && !(prefix.contains('>') && previous.trim_end() == prefix.trim_end())
    {
        // Keep the separating line inside a quote, including a callout.
        if prefix.contains('>') {
            text.push_str(prefix);
        }
        text.push_str(nl);
    }
    text.push_str(prefix);
    let header = start + text.len();
    for physical in 0..=height {
        if physical > 0 {
            text.push_str(nl);
            text.push_str(&next);
        }
        let before = text.len();
        text.push('|');
        for x in 0..width {
            let field = if physical == 1 {
                " --- "
            } else if let Some(rows) = data {
                &rows[physical.saturating_sub(1)][x]
            } else {
                "  "
            };
            text.push_str(field);
            text.push('|');
        }
        if text.len() - before > super::tsv::MAX_LINE {
            return Err("Строка таблицы превысит 8192 байта".into());
        }
    }
    if end < src.len()
        && (data.is_none()
            || src[end..]
                .split_once('\n')
                .is_some_and(|(_, tail)| tail.lines().next().is_some_and(|s| !s.trim().is_empty())))
    {
        text.push_str(nl);
        if next.contains('>') {
            text.push_str(&next);
        }
    }
    let edit = checked(src, start..end, text, header, height + 1, width, (0, 0))?;
    if !edit.body_only(src) {
        return Err("Таблица не может менять свойства заметки".into());
    }
    Ok(edit)
}

#[cfg(test)]
mod tests {
    use crate::{TableAction, edit_table, markdown_rows, table_from_tsv};

    #[test]
    fn empty_containers_share_table_insertion_and_tsv_layout() {
        for (marker, indent) in [
            ("- ", "  "),
            ("17. ", "    "),
            ("> 3) ", ">    "),
            ("> > ", "> > "),
            ("- > ", "  > "),
        ] {
            for external in [false, true] {
                let src = format!("---\r\nkey: keep\r\n---\r\n\r\n{marker}\r\n\r\nend");
                let at = src.find(marker).unwrap() + marker.len();
                let edit = if external {
                    table_from_tsv(&src, at..at, Some("Имя\tГде\nЁж\tА|Б")).unwrap()
                } else {
                    edit_table(&src, &[(at..at, false)], TableAction::InsertSized(2, 2)).unwrap()
                };
                let mut out = src.clone();
                out.replace_range(edit.range, &edit.text);
                let rows = markdown_rows(&out);
                assert_eq!(rows.len(), 3, "{out}");
                assert!(out.starts_with(&src[..at]));
                assert_eq!(&out[rows[1].line_start..rows[1].source.start], indent);
                assert_eq!(&out[rows[2].line_start..rows[2].source.start], indent);
                assert_eq!(
                    &out[edit.selections[0].0.clone()],
                    if external { "Имя" } else { "" }
                );
                assert!(out.ends_with("\r\n\r\nend"));
                if external {
                    assert!(out.contains("А\\|Б"));
                }
            }
        }
    }

    #[test]
    fn insertion_leaves_task_text_code_and_setext_markers_alone() {
        for src in [
            "- [ ] ",
            "> Уже есть текст",
            "title\n-",
            "> * * * ",
            "- - - ",
            "~~~\n> ",
            "1.",
            "---\n> ",
        ] {
            let at = src.len();
            assert!(edit_table(src, &[(at..at, false)], TableAction::InsertTable).is_err());
            assert!(table_from_tsv(src, at..at, Some("A\tB")).is_err());
        }
    }
}
