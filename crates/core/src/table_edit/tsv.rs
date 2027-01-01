use super::{FormatEdit, Range, Result, escape_pipes};

pub(super) const MAX_LINE: usize = 8192;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Start,
    Bare,
    Quoted,
    Closed,
}

/// Parse one logical spreadsheet record at a time. Quoted newlines and tabs
/// live inside a cell. Never pass them through as Markdown table boundaries.
pub(super) fn parse(text: &str) -> Result<Vec<Vec<String>>> {
    parse_records(text, true)
}

pub(crate) fn parse_properties(text: &str) -> Result<Vec<Vec<String>>> {
    parse_records(text, false)
}

fn parse_records(text: &str, markdown: bool) -> Result<Vec<Vec<String>>> {
    if text.len() > 4 * 1024 * 1024 {
        return Err("Диапазон больше 4 МиБ".into());
    }
    if text.is_empty() {
        return Err("В буфере нет текста".into());
    }
    let mut data: Vec<Vec<String>> = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut state = State::Start;
    let mut chars = text.chars().peekable();
    let mut line_len = 0usize;
    loop {
        let c = match chars.next() {
            Some('\r') if chars.peek() == Some(&'\n') => {
                chars.next();
                Some('\n')
            }
            Some('\r' | '\0') => return Err("Недопустимый символ в ячейке".into()),
            other => other,
        };
        if state == State::Quoted {
            match c {
                None => return Err("Незакрытые кавычки в ячейке".into()),
                Some('"') if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"')
                }
                Some('"') => state = State::Closed,
                Some('\n') if markdown => cell.push_str("<br>"),
                Some('\t') if markdown => cell.push_str("&#9;"),
                Some(c) => cell.push(c),
            }
        } else if matches!(c, None | Some('\t' | '\n')) {
            if row.len() == 64 {
                return Err("В таблице может быть до 64 столбцов".into());
            }
            if markdown {
                let field = escape_pipes(&cell);
                line_len += field.len() + 2 + usize::from(!row.is_empty());
                if line_len > MAX_LINE {
                    return Err("Строка таблицы превысит 8192 байта".into());
                }
                row.push(format!(" {field} "));
            } else {
                if data.len() >= 128 {
                    return Err("За один раз можно вставить до 128 строк".into());
                }
                row.push(std::mem::take(&mut cell));
            }
            cell.clear();
            state = State::Start;
            if c != Some('\t') {
                if data.len() == 10000 {
                    return Err("Больше 10 000 строк".into());
                }
                if data.first().is_some_and(|first| first.len() != row.len()) {
                    return Err("Строки буфера содержат разное число ячеек".into());
                }
                data.push(std::mem::take(&mut row));
                line_len = 0;
                if c.is_none() || chars.peek().is_none() {
                    break;
                }
            }
        } else if state == State::Closed {
            return Err("После закрывающей кавычки нужен разделитель ячеек".into());
        } else if state == State::Start && c == Some('"') {
            state = State::Quoted;
        } else if let Some(c) = c {
            state = State::Bare;
            cell.push(c);
        }
        if cell.len() > MAX_LINE {
            return Err("Слишком длинная ячейка".into());
        }
    }
    Ok(data)
}

// A matching indentation alone is not proof of a shared list item.
// Reject a selection that enters a child item or leaves its innermost quote.
fn same_container(src: &str, range: Range<usize>) -> bool {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    let body = crate::properties::body(src);
    let offset = src.len() - body.len();
    let mut enclosed = false;
    for (event, span) in Parser::new_ext(body, Options::ENABLE_TABLES).into_offset_iter() {
        let start = span.start + offset;
        if start >= range.end {
            break;
        }
        if span.end + offset <= range.start {
            continue;
        }
        match event {
            Event::Start(Tag::Item | Tag::BlockQuote(_)) => {
                if start >= range.start || span.end + offset < range.end {
                    return false;
                }
                enclosed = true;
            }
            Event::Start(Tag::CodeBlock(_) | Tag::Table(_) | Tag::HtmlBlock) => return false,
            _ => {}
        }
    }
    enclosed
}

/// Selecting from column zero keeps every field literal. Starting after
/// an explicit Markdown prefix instead preserves the enclosing block.
pub fn table_from_tsv(
    src: &str,
    selection: Range<usize>,
    external: Option<&str>,
) -> Result<FormatEdit> {
    let selected = src
        .get(selection.clone())
        .ok_or("Положение курсора изменилось")?;
    if let Some(tsv) = external {
        let data = parse(tsv)?;
        return super::insert::insert(src, selection, data.len(), data[0].len(), Some(&data), None);
    }
    let body = selected
        .strip_suffix("\r\n")
        .or_else(|| selected.strip_suffix('\n'))
        .unwrap_or(selected);
    let end = selection.start + body.len();
    if body.is_empty()
        || !(end == src.len() || src[end..].starts_with('\n') || src[end..].starts_with("\r\n"))
    {
        return Err("Выделите полные строки текста для преобразования".into());
    }
    let start = src[..selection.start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &src[start..selection.start];
    let indent = super::insert::continuation(prefix, prefix.len())?;
    let data = if prefix.is_empty() {
        parse(selected)?
    } else {
        if selected.len() > 4 * 1024 * 1024 {
            return Err("Диапазон больше 4 МиБ".into());
        }
        if !same_container(src, selection.start..end) {
            return Err("Выделите данные внутри одного пункта списка или цитаты".into());
        }
        let heading = src[start..end].lines().next().unwrap_or_default();
        if crate::reading::checkbox(heading).is_some() {
            return Err("Выберите данные под задачей на отдельной строке".into());
        }
        // Strip the exact container from physical lines before interpreting
        // quoted TSV records. Whitespace within fields must survive verbatim.
        let mut lines = selected.split_inclusive('\n');
        let mut fields = String::with_capacity(selected.len());
        fields.push_str(lines.next().unwrap_or_default());
        for line in lines {
            fields.push_str(
                line.strip_prefix(indent.as_str())
                    .ok_or("Продолжения строк должны иметь одинаковый отступ и маркеры цитаты")?,
            );
        }
        parse(&fields)?
    };
    super::insert::insert(
        src,
        selection.start..end,
        data.len(),
        data[0].len(),
        Some(&data),
        Some(indent),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_records_preserve_containers_and_quoted_breaks() {
        for (marker, indent) in [("> ", "> "), ("12. ", "    "), ("> - ", ">   ")] {
            let src =
                format!("{marker}Имя\tГде\r\n{indent}Ёж\t\"Лес\r\n{indent}и сад\"\r\n\r\nend");
            let end = src.find("\r\n\r\n").unwrap();
            for stop in [end, end + 2] {
                let edit = table_from_tsv(&src, marker.len()..stop, None).unwrap();
                let mut after = src.clone();
                after.replace_range(edit.range, &edit.text);
                assert_eq!(
                    after,
                    format!(
                        "{marker}| Имя | Где |\r\n{indent}| --- | --- |\r\n{indent}| Ёж | Лес<br>и сад |\r\n\r\nend"
                    )
                );
                assert_eq!(&after[edit.selections[0].0.clone()], "Имя");
            }
        }
        let literal = "> A\tB\n> C\tD";
        let edit = table_from_tsv(literal, 0..literal.len(), None).unwrap();
        let mut out = literal.to_owned();
        out.replace_range(edit.range, &edit.text);
        assert!(out.starts_with("| > A | B |"));
        for src in [
            "- A\tB\n- C\tD",
            "> A\tB\nC\tD",
            "- [ ] A\tB",
            "x A\tB",
            "- A\tB\n  - C\tD",
            "> A\tB\n> > C\tD",
            "  A\tB\n  C\tD",
        ] {
            assert!(table_from_tsv(src, 2..src.len(), None).is_err());
        }
    }
}
