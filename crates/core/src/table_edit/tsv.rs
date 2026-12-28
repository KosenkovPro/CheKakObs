use super::{FormatEdit, Range, Result, checked, escape_pipes};

const MAX_LINE: usize = 8192;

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

/// With external TSV, insert at an empty line. Otherwise convert only complete
/// selected lines. Preserve the newline following the last selected record.
pub fn table_from_tsv(
    src: &str,
    selection: Range<usize>,
    external: Option<&str>,
) -> Result<FormatEdit> {
    let selected = src
        .get(selection.clone())
        .ok_or("Положение курсора изменилось")?;
    let start = src[..selection.start].rfind('\n').map_or(0, |i| i + 1);
    let (end, tsv) = if let Some(tsv) = external {
        let end = src[start..]
            .find(['\r', '\n'])
            .map_or(src.len(), |i| start + i);
        if selection.end > end || !src[start..end].trim().is_empty() {
            return Err("Поставьте курсор на пустую строку".into());
        }
        (end, tsv)
    } else {
        let body = selected
            .strip_suffix("\r\n")
            .or_else(|| selected.strip_suffix('\n'))
            .unwrap_or(selected);
        let end = selection.start + body.len();
        if start != selection.start
            || !(end == src.len() || src[end..].starts_with('\n') || src[end..].starts_with("\r\n"))
            || body.is_empty()
        {
            return Err("Выделите полные строки текста для преобразования".into());
        }
        (end, selected)
    };
    let data = parse(tsv)?;
    let width = data[0].len();
    let nl = if src.contains("\r\n") { "\r\n" } else { "\n" };
    let mut text = String::new();
    if start > 0
        && src[..start]
            .lines()
            .next_back()
            .is_some_and(|s| !s.trim().is_empty())
    {
        text.push_str(nl)
    }
    let header = start + text.len();
    for (i, row) in data.iter().enumerate() {
        if i > 0 {
            text.push_str(nl)
        }
        let before = text.len();
        text.push('|');
        for field in row {
            text.push_str(field);
            text.push('|');
        }
        if text.len() - before > MAX_LINE {
            return Err("Строка таблицы превысит 8192 байта".into());
        }
        if i == 0 {
            text.push_str(nl);
            text.push('|');
            for _ in 0..width {
                text.push_str(" --- |")
            }
        }
    }
    if end < src.len()
        && src[end..]
            .split_once('\n')
            .is_some_and(|(_, tail)| tail.lines().next().is_some_and(|s| !s.trim().is_empty()))
    {
        text.push_str(nl);
    }
    let edit = checked(src, start..end, text, header, data.len() + 1, width, (0, 0))?;
    if !edit.body_only(src) {
        return Err("Таблица не может менять свойства заметки".into());
    }
    Ok(edit)
}
